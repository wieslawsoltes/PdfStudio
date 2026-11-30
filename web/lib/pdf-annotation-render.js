/** PDF.js exposes indirect annotation identities as nR or nRg. Validate the
 * exact identities returned by getAnnotations before using its public storage
 * render mode. Direct/legacy identities retain the exact source-strip path. */
export function rendererAnnotationIds(ids) {
  const result = [];
  for (const id of ids || []) {
    const match = /^(\d+) (\d+) R$/.exec(id);
    if (!match) return null;
    const number = Number(match[1]),
      generation = Number(match[2]);
    if (!Number.isSafeInteger(number) || !Number.isSafeInteger(generation)) return null;
    result.push(`${number}R${generation ? generation : ''}`);
  }
  return result;
}

/** The owning document lease serializes this temporary render selection.
 * AnnotationMode.ENABLE_STORAGE respects noView/noPrint for selected source
 * annotations while preserving every unmanaged appearance and native widget.
 * Restoring exact entries also makes duplicate project views independent. */
export async function withHiddenRenderAnnotations(pdf, ids, action) {
  const storage = pdf.annotationStorage,
    previous = new Map();
  try {
    for (const id of new Set(ids)) {
      const value = storage.getRawValue(id);
      previous.set(id, value);
      // setValue merges into an existing object. Replace the entry temporarily
      // so external references to the original form value are never mutated.
      storage.remove(id);
      storage.setValue(id, { ...value, noView: true, noPrint: true });
    }
    return await action();
  } finally {
    for (const [id, value] of previous) {
      storage.remove(id);
      if (value !== undefined) storage.setValue(id, value);
    }
  }
}
