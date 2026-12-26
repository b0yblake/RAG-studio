// The profile of a document, its history, and who else may read it (L12,
// ADR 0014). Every reply is checked before it is shown.

import { type Api, type Outcome, createApi, isRecord } from '../api.ts';
import {
  type DocumentInfo,
  type DraftInfo,
  type Origin,
  type Person,
  type Standing,
  enc,
  field,
  optStr,
  parseDocument,
  parseDraft,
  parseOrigin,
  parsePerson,
  parseStanding,
  parsed,
  projectPath,
  str,
} from '../libraryApi.ts';

export interface Named {
  id: string;
  path: string;
}

export interface Checked extends Named {
  revision_id: string;
  /** Whether that revision is still the published one. */
  current: boolean;
}

export interface Profile {
  id: string;
  kind: string;
  code: string;
  scope: string;
  owner: Person;
  source: string;
  tests: string;
  effective_from: string;
  effective_to: string | null;
  supersedes: Named | null;
  requires: Named[];
  checked: Checked[];
  /** `proposed`, `approved`, `replaced`, `rejected` or `cancelled`. */
  state: string;
  proposed_by: string;
  proposed_at: string;
  decided_by: string | null;
  decided_at: string | null;
  reason: string | null;
}

export interface ProfileReport {
  etag: string;
  kind: string | null;
  approved: Profile | null;
  proposed: Profile | null;
  history: Profile[];
  standing: Standing | null;
  replaced_by: (Named & { from: string; published: boolean }) | null;
  required_by: Named[];
  can_propose: boolean;
  can_decide: boolean;
}

/** What a person fills in; documents by id, times in UTC. */
export interface ProfileInput {
  kind: string;
  code: string;
  scope: string;
  owner_id: string | null;
  source: string;
  tests: string;
  effective_from: string;
  effective_to: string | null;
  supersedes: string | null;
  requires: string[];
  checked: string[];
}

export type Decision = { decision: 'approve' } | { decision: 'reject'; reason: string } | { decision: 'cancel' };

export interface Revision extends Origin {
  revision_id: string;
  /** Counts from 1 in the order of publication. */
  number: number;
  state: string;
  author_name: string;
  publisher_name: string | null;
  published_at: string | null;
}

export interface History {
  /** The published revision, as the Hub knew it with this list. */
  head: string | null;
  revisions: Revision[];
  total: number;
}

export interface Member {
  id: string;
  name: string;
}

// ------------------------------------------------------------- parsers ----

function parseNamed(value: unknown): Named | null {
  if (!isRecord(value)) return null;
  const { id, path } = value;
  return str(id) && str(path) ? { id, path } : null;
}

/** A list, or `null` when any item is unreadable. */
function each<T>(value: unknown, parse: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(value)) return null;
  const out: T[] = [];
  for (const item of value as unknown[]) {
    const read = parse(item);
    if (read === null) return null;
    out.push(read);
  }
  return out;
}

function parseChecked(value: unknown): Checked | null {
  const named = parseNamed(value);
  if (named === null || !isRecord(value)) return null;
  const { revision_id: revision, current } = value;
  return str(revision) && typeof current === 'boolean' ? { ...named, revision_id: revision, current } : null;
}

function parseProfile(value: unknown): Profile | null {
  if (!isRecord(value)) return null;
  const { id, kind, code, scope, source, tests, effective_from: from, state } = value;
  const { proposed_by: proposedBy, proposed_at: proposedAt } = value;
  const owner = parsePerson(value['owner']);
  const to = optStr(value['effective_to']);
  const decidedBy = optStr(value['decided_by']);
  const decidedAt = optStr(value['decided_at']);
  const reason = optStr(value['reason']);
  const supersedes = value['supersedes'] === null ? null : parseNamed(value['supersedes']);
  const requires = each(value['requires'], parseNamed);
  const checked = each(value['checked'], parseChecked);
  if (
    !str(id) ||
    !str(kind) ||
    !str(code) ||
    !str(scope) ||
    !str(source) ||
    !str(tests) ||
    !str(from) ||
    !str(state) ||
    !str(proposedBy) ||
    !str(proposedAt) ||
    owner === null ||
    to === undefined ||
    decidedBy === undefined ||
    decidedAt === undefined ||
    reason === undefined ||
    (supersedes === null && value['supersedes'] !== null) ||
    requires === null ||
    checked === null
  ) {
    return null;
  }
  return {
    id,
    kind,
    code,
    scope,
    owner,
    source,
    tests,
    effective_from: from,
    effective_to: to,
    supersedes,
    requires,
    checked,
    state,
    proposed_by: proposedBy,
    proposed_at: proposedAt,
    decided_by: decidedBy,
    decided_at: decidedAt,
    reason,
  };
}

export function parseReport(value: unknown): ProfileReport | null {
  if (!isRecord(value)) return null;
  const { etag, can_propose: canPropose, can_decide: canDecide } = value;
  const kind = optStr(value['kind']);
  const approved = value['approved'] === null ? null : parseProfile(value['approved']);
  const proposed = value['proposed'] === null ? null : parseProfile(value['proposed']);
  const history = each(value['history'], parseProfile);
  const standing = parseStanding(value['standing']);
  const requiredBy = each(value['required_by'], parseNamed);
  let replacedBy: ProfileReport['replaced_by'] = null;
  if (value['replaced_by'] !== null) {
    const raw = value['replaced_by'];
    const named = parseNamed(raw);
    if (named === null || !isRecord(raw)) return null;
    const { from, published } = raw;
    if (!str(from) || typeof published !== 'boolean') return null;
    replacedBy = { ...named, from, published };
  }
  if (
    !str(etag) ||
    typeof canPropose !== 'boolean' ||
    typeof canDecide !== 'boolean' ||
    kind === undefined ||
    (approved === null && value['approved'] !== null) ||
    (proposed === null && value['proposed'] !== null) ||
    history === null ||
    standing === undefined ||
    requiredBy === null
  ) {
    return null;
  }
  return {
    etag,
    kind,
    approved,
    proposed,
    history,
    standing,
    replaced_by: replacedBy,
    required_by: requiredBy,
    can_propose: canPropose,
    can_decide: canDecide,
  };
}

function parseRevision(value: unknown): Revision | null {
  if (!isRecord(value)) return null;
  const { revision_id: revision, number, state, author_name: author } = value;
  const publisher = optStr(value['publisher_name']);
  const published = optStr(value['published_at']);
  const origin = parseOrigin(value);
  if (
    !str(revision) ||
    typeof number !== 'number' ||
    !str(state) ||
    !str(author) ||
    publisher === undefined ||
    published === undefined ||
    origin === null
  ) {
    return null;
  }
  return {
    ...origin,
    revision_id: revision,
    number,
    state,
    author_name: author,
    publisher_name: publisher,
    published_at: published,
  };
}

export function parseHistory(value: unknown): History | null {
  if (!isRecord(value)) return null;
  const revisions = each(value['revisions'], parseRevision);
  const head = optStr(value['head_revision_id']);
  const { total } = value;
  return revisions === null || head === undefined || typeof total !== 'number' ? null : { head, revisions, total };
}

function parseMember(value: unknown): (Member & { active: boolean }) | null {
  if (!isRecord(value)) return null;
  const { user_id: id, display_name: name, status } = value;
  return str(id) && str(name) && str(status) ? { id, name, active: status === 'active' } : null;
}

// -------------------------------------------------------------- client ----

export interface KnowledgeClient {
  profile(projectId: string, documentId: string): Promise<Outcome<ProfileReport>>;
  /** `etag` names the profile the person saw when they began. */
  propose(projectId: string, documentId: string, etag: string, input: ProfileInput): Promise<Outcome<ProfileReport>>;
  decide(projectId: string, documentId: string, etag: string, decision: Decision): Promise<Outcome<ProfileReport>>;
  history(projectId: string, documentId: string): Promise<Outcome<History>>;
  /** The exact text of one published revision. */
  revisionText(projectId: string, documentId: string, revisionId: string): Promise<Outcome<string>>;
  /** A draft with the text of an earlier revision; `discard` names an unfinished draft to give up. */
  restore(projectId: string, documentId: string, revisionId: string, discard: string | null): Promise<Outcome<DraftInfo>>;
  /** Withdraws the document as it is now, for good. */
  withdraw(projectId: string, documentId: string, etag: string, reason: string): Promise<Outcome<DocumentInfo>>;
  setChannels(projectId: string, documentId: string, channels: string[]): Promise<Outcome<string[]>>;
  /** Active members, for naming an owner (project admins). */
  members(projectId: string): Promise<Outcome<Member[]>>;
}

export function createKnowledgeClient(api: Api = createApi()): KnowledgeClient {
  const document = (projectId: string, documentId: string) => `${projectPath(projectId)}/documents/${enc(documentId)}`;
  return {
    async profile(projectId, documentId) {
      const reply = await api.call('GET', `${document(projectId, documentId)}/profile`);
      return parsed(reply, 200, parseReport);
    },

    async propose(projectId, documentId, etag, input) {
      const reply = await api.call('PUT', `${document(projectId, documentId)}/profile`, {
        body: input,
        headers: { 'If-Match': `"${etag}"` },
      });
      return parsed(reply, 200, parseReport);
    },

    async decide(projectId, documentId, etag, decision) {
      const reply = await api.call('POST', `${document(projectId, documentId)}/profile/decision`, {
        body: decision,
        headers: { 'If-Match': `"${etag}"` },
      });
      return parsed(reply, 200, parseReport);
    },

    async history(projectId, documentId) {
      const reply = await api.call('GET', `${document(projectId, documentId)}/revisions`);
      return parsed(reply, 200, parseHistory);
    },

    async revisionText(projectId, documentId, revisionId) {
      const path = `${document(projectId, documentId)}/revisions/${enc(revisionId)}/source`;
      const reply = await api.call('GET', path, { text: true });
      return parsed(reply, 200, (body) => (str(body) ? body : null));
    },

    async restore(projectId, documentId, revisionId, discard) {
      const body = discard === null ? { from_revision_id: revisionId } : { from_revision_id: revisionId, discard_draft: discard };
      const reply = await api.call('POST', `${document(projectId, documentId)}/drafts`, { body });
      return parsed(reply, 201, (made) => parseDraft(field(made, 'draft')));
    },

    async withdraw(projectId, documentId, etag, reason) {
      const reply = await api.call('POST', `${document(projectId, documentId)}/withdraw`, {
        body: { reason },
        headers: { 'If-Match': `"${etag}"` },
      });
      return parsed(reply, 200, (body) => parseDocument(field(body, 'document')));
    },

    async setChannels(projectId, documentId, channels) {
      const reply = await api.call('PUT', `${document(projectId, documentId)}/channels`, { body: { channels } });
      return parsed(reply, 200, (body) => {
        const allowed = field(body, 'allowed_channels');
        return Array.isArray(allowed) && allowed.every(str) ? allowed : null;
      });
    },

    async members(projectId) {
      const reply = await api.call('GET', `${projectPath(projectId)}/members`);
      return parsed(reply, 200, (body) => {
        const read = each(field(body, 'members'), parseMember);
        return read === null ? null : read.filter((member) => member.active).map(({ id, name }) => ({ id, name }));
      });
    },
  };
}
