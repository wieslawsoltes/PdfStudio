const PDF_TYPE = 'application/pdf';

/** Validate the worker's checkpoint before any asset write or model change.
 * Blob composition shares the immutable source; only the suffix is new data. */
export async function preparePdfCheckpoint(result, sourceId, assets) {
  const bytes = result?.bytes;
  if (!(bytes instanceof Uint8Array)) throw new Error('The PDF checkpoint has no binary data.');
  const checkpoint = result.checkpoint;
  if (!checkpoint) {
    if (!bytes.byteLength) throw new Error('The PDF checkpoint is empty.');
    return { file: new File([bytes], 'Edited document.pdf', { type: PDF_TYPE }) };
  }
  const { kind, baseLength, length } = checkpoint;
  if (
    !['append', 'replace', 'unchanged'].includes(kind) ||
    !Number.isSafeInteger(baseLength) ||
    baseLength < 1 ||
    !Number.isSafeInteger(length) ||
    length < 1 ||
    (kind === 'replace' && length !== bytes.byteLength) ||
    (kind !== 'replace' && length !== baseLength + bytes.byteLength) ||
    (kind === 'unchanged' && bytes.byteLength !== 0) ||
    (result.info?.original_bytes != null && result.info.original_bytes !== length)
  )
    throw new Error('The PDF checkpoint has inconsistent revision metadata.');
  const base = await assets.get(sourceId);
  if (!(base instanceof Blob) || base.size !== baseLength)
    throw new Error('The PDF checkpoint no longer matches its immutable source.');
  const tail = new Blob([bytes], { type: PDF_TYPE }),
    file = new File(kind === 'replace' ? [tail] : [base, tail], 'Edited document.pdf', {
      type: PDF_TYPE,
    });
  if (file.size !== length) throw new Error('The PDF checkpoint has an invalid document size.');
  return {
    file,
    // revisePdf calls this only after its source/review/geometry validation.
    persistSource: async (candidate, id) => {
      if (candidate !== file) throw new Error('The validated PDF checkpoint was replaced.');
      return kind !== 'replace' && typeof assets.putRevision === 'function'
        ? assets.putRevision(sourceId, tail, { id, baseSize: baseLength })
        : assets.put(file, id);
    },
  };
}

/** Internal callers consume the Blob-backed revision without allocating a
 * complete Uint8Array. The public compatibility API can request those bytes. */
export function checkpointResult(result, file, sourceId) {
  if (!result.checkpoint) return { ...result, sourceBlob: file, sourceId };
  const { bytes, ...inspection } = result;
  return {
    ...inspection,
    ...(result.checkpoint.kind === 'replace' ? { bytes } : {}),
    sourceBlob: file,
    sourceId,
  };
}
