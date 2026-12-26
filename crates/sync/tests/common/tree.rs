//! A temporary folder that looks like a person's repository, with something
//! of every kind that must never leave it. Every such file holds a marker
//! of its own, so a leak says which one it was.

use std::path::{Path, PathBuf};

pub const MARK: &str = "MARKER";

pub fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

/// A link to a folder that needs no special right on Windows.
pub fn junction(at: &Path, to: &Path) {
    let made = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(at)
        .arg(to)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("mklink");
    assert!(made.success(), "junction {}", at.display());
}

/// Windows' own "hidden", without a dot in the name.
pub fn hide(path: &Path) {
    let done = std::process::Command::new("attrib.exe")
        .arg("+h")
        .arg(path)
        .status()
        .expect("attrib");
    assert!(done.success(), "hide {}", path.display());
}

pub struct Tree {
    dir: tempfile::TempDir,
}

/// What is left out of `docs/rag`: the path and the stable reason.
pub const LEFT_OUT: &[(&str, &str)] = &[
    ("docs/rag/.env", "environment"),
    ("docs/rag/.git-notes.md", "hidden"),
    ("docs/rag/AGENTS.md", "agent_instructions"),
    ("docs/rag/an.md", "hidden"),
    ("docs/rag/anh.png", "other_type"),
    ("docs/rag/bản nháp.md", "ignored"),
    ("docs/rag/build", "generated"),
    ("docs/rag/cloned", "other_repository"),
    ("docs/rag/hard.md", "hard_link"),
    ("docs/rag/khoa.pem", "key_file"),
    ("docs/rag/khóa trong bài.md", "secret"),
    ("docs/rag/latin1.md", "not_text"),
    ("docs/rag/linked", "link"),
    ("docs/rag/lon.md", "too_large"),
    ("docs/rag/node_modules", "dependencies"),
    ("docs/rag/riêng", "ignored"),
    ("docs/rag/sinh.md", "generated"),
    ("docs/rag/tên lạ [1].md", "unsafe_name"),
    ("docs/rag/trống.md", "empty"),
];

impl Tree {
    pub fn new() -> Self {
        let tree = Self {
            dir: tempfile::tempdir().expect("tmp"),
        };
        let root = tree.root();
        write(&root.join(".git/HEAD"), "ref: refs/heads/main\n");
        write(&root.join(".gitignore"), "riêng/\n/docs/rag/*.log\n");
        write(&root.join(".git/info/exclude"), "bản nháp.md\n");
        // What may be sent.
        write(
            &root.join("docs/rag/payment.md"),
            "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n",
        );
        write(
            &root.join("docs/rag/quy định/hoàn tiền.md"),
            "# Hoàn tiền\n\nHoàn trong 3 ngày làm việc.\n",
        );
        tree
    }

    /// Adds one of everything in [`LEFT_OUT`].
    pub fn with_everything_left_out(self) -> Self {
        let root = self.root();
        // cmd.exe reads a "/" in a path as a switch.
        let rag = self.file("docs/rag");
        let mark = |name: &str| format!("# {MARK}-{name}\n");
        write(&rag.join(".env"), &format!("KEY={MARK}-ENV\n"));
        write(&rag.join(".git-notes.md"), &mark("DOTFILE"));
        write(&rag.join("AGENTS.md"), &mark("AGENTS"));
        write(&rag.join("an.md"), &mark("HIDDEN"));
        hide(&rag.join("an.md"));
        write(&rag.join("anh.png"), &mark("PNG"));
        write(&rag.join("bản nháp.md"), &mark("EXCLUDE"));
        write(&rag.join("build/ra.md"), &mark("BUILD"));
        write(&rag.join("cloned/.git/HEAD"), "ref: refs/heads/main\n");
        write(&rag.join("cloned/khác.md"), &mark("CLONED"));
        write(&rag.join("khoa.pem"), &mark("PEM"));
        write(
            &rag.join("khóa trong bài.md"),
            &format!("# {MARK}-KEYTEXT\ntoken ghp_{}\n", "aB3".repeat(12)),
        );
        std::fs::write(rag.join("latin1.md"), b"# MARKER-LATIN1 \xE9\n").expect("write");
        write(&self.outside().join("ngoài.md"), &mark("OUTSIDE"));
        junction(&rag.join("linked"), &self.outside());
        write(&self.outside().join("cứng.md"), &mark("HARDLINK"));
        std::fs::hard_link(self.outside().join("cứng.md"), rag.join("hard.md")).expect("hard");
        write(
            &rag.join("lon.md"),
            &format!("{}{}", mark("LARGE"), "x".repeat(512 * 1024)),
        );
        write(&rag.join("node_modules/gói/readme.md"), &mark("DEPENDENCY"));
        write(&rag.join("riêng/lương.md"), &mark("IGNORED"));
        write(
            &rag.join("sinh.md"),
            &format!("<!-- @generated -->\n{}", mark("GENERATED")),
        );
        write(&rag.join("tên lạ [1].md"), &mark("NAME"));
        write(&rag.join("trống.md"), " \n");
        // Beside `docs/rag`, never looked at.
        write(&root.join("README.md"), &mark("README"));
        write(&root.join("docs/khác/ghi chú.md"), &mark("OTHERDOCS"));
        self
    }

    pub fn root(&self) -> PathBuf {
        self.dir.path().join("kho")
    }

    pub fn outside(&self) -> PathBuf {
        self.dir.path().join("ngoài")
    }

    pub fn file(&self, rel: &str) -> PathBuf {
        rag_sync::disk::join(&self.root(), rel)
    }
}
