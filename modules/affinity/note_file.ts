// Affinity TG adapter — note + file create. Both attach to a parent entity
// (note → org or person; file → org), so neither has independent identity.
//
//   • Note  — lifts v3 `executeNote`'s non-LLM path: the `content` field is
//     written verbatim as a note on the parent. (The v3 prompt-driven note
//     generation is an authoring affordance, not adapter behaviour — under
//     TGs the author writes an expression that produces the content, so the
//     adapter just persists what it's handed.)
//   • File  — lifts v3 `executeFile`: a File-typed value (a Resource handle)
//     is read from the host and uploaded to the parent organization.

import type { AffinityOperations } from './operations';
import type { FileRef, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { ModuleFileStreams } from 'module-kit/define';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { singleParentLink } from 'engine-contracts/adapter';
import { logger } from 'movement-engine/public/log';
import { decodedFixedType, AFFINITY_ADAPTER_TYPE } from './types';
import { createNoopTracer } from './shared';

// ── Note ─────────────────────────────────────────────────────────────────────

export async function createNote(input: {
  operations: AffinityOperations;
  write: WriteInput;
}): Promise<WriteResult> {
  const { operations, write } = input;
  // A note belongs to a single owner — the lone parent of this write: an
  // organization, person, or opportunity (`org-[:Notes]->`), or another NOTE
  // when the write rides the reply edge (`note-[:Replies]->`, v1 `parent_id`).
  const parentLink = singleParentLink(write);
  if (!parentLink) {
    throw new Error(
      'AffinityAdapter.createNote: requires a parent organization, person, opportunity, or note (a reply).',
    );
  }
  const parentDecoded = decodedFixedType(parentLink.recordType);
  const parentId = Number(parentLink.externalId);
  if (!Number.isInteger(parentId)) {
    throw new Error(
      `AffinityAdapter.createNote: parent externalId "${parentLink.externalId}" is not numeric.`,
    );
  }

  const content = typeof write.fields.content === 'string' ? write.fields.content : '';
  if (!content.trim()) {
    // A note with nothing in it is not written, and a write that reports
    // success while writing nothing is a note silently lost.
    throw new WriteNotAppliedError(
      'AffinityAdapter.createNote: the note\'s Content is empty, so no note was written. Give the note its Content.',
    );
  }

  const created = await operations.createNote({
    organizationId: parentDecoded?.entity === 'organization' ? parentId : undefined,
    personId: parentDecoded?.entity === 'person' ? parentId : undefined,
    opportunityId: parentDecoded?.entity === 'opportunity' ? parentId : undefined,
    parentNoteId: parentDecoded?.entity === 'note' ? parentId : undefined,
    content,
    tracer: createNoopTracer(),
  });

  return {
    adapterType: AFFINITY_ADAPTER_TYPE,
    externalId: created ? String(created.id) : '',
    data: {},
  };
}

// ── File ─────────────────────────────────────────────────────────────────────

/** The File-typed value the engine delivers — a branded `FileRef` descriptor
 *  (adapter.ts), redeemed for its bytes here on the host side, with `name` /
 *  `contentType` metadata top-level. Inline `content` is text composed in
 *  the program body, for a file with no `source`. `url` is display-only — never the bytes. */
interface FileValue extends FileRef {
  url?: string | null;
  content?: string;
}

function asFileValue(raw: unknown): FileValue | null {
  if (!raw || typeof raw !== 'object') return null;
  return raw as FileValue;
}

export async function createFile(input: {
  operations: AffinityOperations;
  /** Where the `File` value's bytes come from: the host's files, read as a stream. */
  host: { files: Pick<ModuleFileStreams, 'read'> };
  write: WriteInput;
}): Promise<WriteResult> {
  const { operations, host, write } = input;
  // A file belongs to a single owning record — the lone parent: an
  // organization, person, or opportunity (POST /entity-files takes exactly
  // one of organization_id / person_id / opportunity_id).
  const parentLink = singleParentLink(write);
  const parentEntity = parentLink ? decodedFixedType(parentLink.recordType)?.entity : undefined;
  if (
    !parentLink ||
    (parentEntity !== 'organization' && parentEntity !== 'person' && parentEntity !== 'opportunity')
  ) {
    throw new Error(
      'AffinityAdapter.createFile: requires a parent organization, person, or opportunity.',
    );
  }
  const parentId = Number(parentLink.externalId);
  if (!Number.isInteger(parentId)) {
    throw new Error(
      `AffinityAdapter.createFile: parent externalId "${parentLink.externalId}" is not numeric.`,
    );
  }

  const fileValue = asFileValue(write.fields.file);
  if (!fileValue) {
    throw new WriteNotAppliedError('AffinityAdapter.createFile: the write gives no File, so nothing was uploaded. Give the write its File.');
  }

  const fileName = fileValue.name ?? 'file';
  const part = uploadPart({ fileValue, fileName, host });
  await operations.getClient().uploadEntityFile({ entity: { id: parentId }, entityType: parentEntity, file: part });
  logger.info(`[AffinityAdapter.createFile] uploaded "${fileName}" to ${parentEntity} ${parentId}`);

  return {
    adapterType: AFFINITY_ADAPTER_TYPE,
    externalId: '',
    data: { name: fileName },
  };
}

/**
 * The file as one multipart part. Affinity takes a file in one request that
 * declares its length, so a file with no length is refused before anything is
 * sent. Text composed in the program body is its UTF-8 bytes; any other file is
 * read from the host as a stream, opened again for each attempt.
 */
function uploadPart({ fileValue, fileName, host }: { fileValue: FileValue; fileName: string; host: { files: Pick<ModuleFileStreams, 'read'> } }) {
  // As written: the multipart part escapes what a header cannot hold, and a
  // percent-encoded name would show in Affinity as `r%C3%A9sum%C3%A9.pdf`.
  const filename = fileName;
  if (fileValue.source === undefined && typeof fileValue.content === 'string') {
    const bytes = new TextEncoder().encode(fileValue.content);
    return { filename, contentType: fileValue.contentType ?? 'text/plain', length: bytes.length, source: bytes };
  }
  const { size } = fileValue;
  if (fileValue.source === undefined || size === undefined || !Number.isSafeInteger(size) || size < 0) {
    throw new WriteNotAppliedError(
      `AffinityAdapter.createFile: the file "${fileName}" carries no length, and Affinity takes a file in one request that declares its length. ` +
        'A file made from a web address has no length: pass a file that came from a module or was stored instead.',
    );
  }
  return { filename, contentType: fileValue.contentType ?? 'application/octet-stream', length: size, source: () => host.files.read(fileValue) };
}
