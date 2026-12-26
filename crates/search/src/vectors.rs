//! The vectors a hybrid search compares the question with (L13-T02).
//!
//! Every search compares with every chunk of the caller's scope. Looking up
//! ten thousand vectors by key takes far longer than comparing them, so the
//! Hub keeps the sets it searched lately in memory ([`VectorCache`]).
//!
//! It decides nothing: which chunk sets are searched is read from the
//! database at every search, with the rights and revisions of that moment,
//! and only those sets are asked for here. A chunk set is made from one
//! text and never changes, so what is kept cannot go out of date. Chunks
//! are known by their place in the set, not by their row: a set that was
//! cleaned up and made again has other rows. No text is kept, only whether
//! a chunk names an item by its code.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rag_index::fold::names_item;
use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

/// A set nobody searched for so long leaves the memory, such as one of a
/// replaced or withdrawn document.
const UNUSED: Duration = Duration::from_secs(600);

/// The vectors of one chunk set under one model.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SetVectors {
    dimensions: usize,
    chunks: Vec<Place>,
    values: Vec<f32>,
}

/// A chunk of a set, without its vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) ordinal: i64,
    /// Whether it names an item by its code ([`names_item`]).
    pub(crate) names_items: bool,
}

impl SetVectors {
    /// Each chunk with its similarity to the question: the dot product of
    /// two unit vectors.
    pub(crate) fn similarities<'a>(
        &'a self,
        question: &'a [f32],
    ) -> impl Iterator<Item = (Place, f64)> + 'a {
        let vectors = self.values.chunks_exact(self.dimensions.max(1));
        self.chunks.iter().zip(vectors).map(|(chunk, vector)| {
            let pairs = question.iter().zip(vector);
            let sum = pairs.map(|(q, x)| f64::from(*q) * f64::from(*x)).sum();
            (*chunk, sum)
        })
    }

    fn bytes(&self) -> usize {
        size_of_val(self.values.as_slice()) + size_of_val(self.chunks.as_slice())
    }
}

/// Reads the vectors of a set, and whether every chunk of it has one. A
/// vector of other dimensions or with a value that is no number is not of
/// this model: it is never used.
fn load(
    conn: &Connection,
    set_id: &str,
    model_id: &str,
    dimensions: usize,
) -> rusqlite::Result<(SetVectors, bool)> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.ordinal, e.vector, f.codes
         FROM chunks c
         JOIN chunks_fts f ON f.rowid = c.pk
         JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk AND ce.model_id = ?2
         JOIN embeddings e ON e.project_id = ce.project_id AND e.model_id = ce.model_id
              AND e.input_key = ce.input_key
         WHERE c.chunk_set_id = ?1 ORDER BY c.ordinal",
    )?;
    let mut set = SetVectors {
        dimensions,
        ..SetVectors::default()
    };
    let mut rows = stmt.query(params![set_id, model_id])?;
    while let Some(row) = rows.next()? {
        let stored = row.get_ref(1)?.as_blob()?;
        let values = stored.as_chunks::<4>().0.iter();
        let values = values.map(|bytes| f32::from_le_bytes(*bytes));
        if stored.len() == dimensions * 4 && values.clone().all(f32::is_finite) {
            let codes = row.get_ref(2)?.as_str()?;
            set.chunks.push(Place {
                ordinal: row.get(0)?,
                names_items: codes.split_ascii_whitespace().any(names_item),
            });
            set.values.extend(values);
        }
    }
    let chunks: Option<i64> = conn
        .prepare_cached("SELECT chunk_count FROM chunk_sets WHERE id = ?1")?
        .query_row([set_id], |row| row.get(0))
        .optional()?;
    let complete = chunks.is_some_and(|n| usize::try_from(n) == Ok(set.chunks.len()));
    Ok((set, complete))
}

struct Kept {
    vectors: Arc<SetVectors>,
    used: Instant,
}

#[derive(Default)]
struct Sets {
    /// By chunk set and model.
    kept: HashMap<(String, String), Kept>,
    bytes: usize,
}

impl Sets {
    fn remove(&mut self, key: &(String, String)) {
        if let Some(gone) = self.kept.remove(key) {
            self.bytes -= gone.vectors.bytes();
        }
    }
}

/// The vectors of the chunk sets searched lately, up to a size.
pub struct VectorCache {
    sets: Mutex<Sets>,
    most_bytes: usize,
}

impl std::fmt::Debug for VectorCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VectorCache")
            .field("bytes", &self.bytes())
            .finish_non_exhaustive()
    }
}

impl VectorCache {
    pub fn new(most_bytes: usize) -> Self {
        Self {
            sets: Mutex::default(),
            most_bytes,
        }
    }

    fn sets(&self) -> MutexGuard<'_, Sets> {
        self.sets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes of vectors kept now.
    pub fn bytes(&self) -> usize {
        self.sets().bytes
    }

    /// Lets go of the sets nobody used lately.
    fn sweep(&self, now: Instant) {
        let mut sets = self.sets();
        let old = |kept: &Kept| now.saturating_duration_since(kept.used) >= UNUSED;
        let gone = sets.kept.iter().filter(|(_, kept)| old(kept));
        let gone: Vec<_> = gone.map(|(key, _)| key.clone()).collect();
        for key in &gone {
            sets.remove(key);
        }
    }

    fn keep(&self, key: (String, String), vectors: Arc<SetVectors>) {
        let more = vectors.bytes();
        if more > self.most_bytes {
            return;
        }
        let mut sets = self.sets();
        sets.remove(&key);
        while sets.bytes + more > self.most_bytes {
            let oldest = sets.kept.iter().min_by_key(|(_, kept)| kept.used);
            let Some(oldest) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            sets.remove(&oldest);
        }
        sets.bytes += more;
        let used = Instant::now();
        sets.kept.insert(key, Kept { vectors, used });
    }

    fn get(
        &self,
        conn: &Connection,
        set_id: &str,
        model_id: &str,
        dimensions: usize,
    ) -> rusqlite::Result<Arc<SetVectors>> {
        let key = (set_id.to_owned(), model_id.to_owned());
        if let Some(kept) = self.sets().kept.get_mut(&key)
            && kept.vectors.dimensions == dimensions
        {
            kept.used = Instant::now();
            return Ok(Arc::clone(&kept.vectors));
        }
        let (vectors, complete) = load(conn, set_id, model_id, dimensions)?;
        let vectors = Arc::new(vectors);
        // One still being embedded is read again next time.
        if complete {
            self.keep(key, Arc::clone(&vectors));
        }
        Ok(vectors)
    }
}

/// The vectors of each of `sets`, in order, from memory where possible.
pub(crate) fn each_set<'s>(
    conn: &Connection,
    cache: Option<&VectorCache>,
    sets: impl Iterator<Item = &'s str>,
    model_id: &str,
    dimensions: usize,
    mut use_set: impl FnMut(&SetVectors),
) -> rusqlite::Result<()> {
    if let Some(cache) = cache {
        cache.sweep(Instant::now());
    }
    for set_id in sets {
        match cache {
            Some(cache) => use_set(&*cache.get(conn, set_id, model_id, dimensions)?),
            None => use_set(&load(conn, set_id, model_id, dimensions)?.0),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(ordinal: i64) -> Place {
        Place {
            ordinal,
            names_items: false,
        }
    }

    fn set(n: usize) -> Arc<SetVectors> {
        Arc::new(SetVectors {
            dimensions: 2,
            chunks: (0..n as i64).map(place).collect(),
            values: vec![0.5; 2 * n],
        })
    }

    fn key(name: &str) -> (String, String) {
        (name.to_owned(), "m".to_owned())
    }

    #[test]
    fn the_memory_is_bounded_and_the_least_used_set_goes_first() {
        // A chunk of two dimensions takes 24 bytes with its place.
        let cache = VectorCache::new(150);
        cache.keep(key("a"), set(2));
        cache.keep(key("b"), set(2));
        assert_eq!(cache.bytes(), 96);
        cache.sets().kept.get_mut(&key("a")).expect("a").used += Duration::from_secs(1);
        cache.keep(key("c"), set(3));
        assert_eq!(cache.bytes(), 120);
        let names = |cache: &VectorCache| {
            let mut names: Vec<String> = cache.sets().kept.keys().map(|k| k.0.clone()).collect();
            names.sort();
            names
        };
        assert_eq!(names(&cache), ["a", "c"]);
        // One that does not fit at all pushes nothing out.
        cache.keep(key("d"), set(7));
        assert_eq!(names(&cache), ["a", "c"]);
        // Kept again, it is not counted twice.
        cache.keep(key("c"), set(3));
        assert_eq!(cache.bytes(), 120);
        // What nobody searched for ten minutes is let go.
        cache.sweep(Instant::now());
        assert_eq!(names(&cache), ["a", "c"]);
        cache.sweep(Instant::now() + UNUSED + Duration::from_secs(5));
        assert_eq!((names(&cache).len(), cache.bytes()), (0, 0));
    }

    #[test]
    fn similarity_is_the_dot_product_with_each_chunk() {
        let set = SetVectors {
            dimensions: 2,
            chunks: vec![place(0), place(4)],
            values: vec![1.0, 0.0, 0.6, 0.8],
        };
        let found: Vec<(Place, f64)> = set.similarities(&[0.0, 1.0]).collect();
        assert_eq!(found, [(place(0), 0.0), (place(4), f64::from(0.8f32))]);
        assert_eq!(SetVectors::default().similarities(&[1.0]).count(), 0);
    }
}
