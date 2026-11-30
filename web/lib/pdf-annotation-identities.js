import { PDFDict } from 'pdf-lib';

/** An annotation identity is scoped by its immutable PDF source and page.
 * Direct dictionaries have no object number; retain only their /Annots slot,
 * never a copy of a potentially enormous serialized annotation dictionary. */
export function annotationSourceIdentity(raw, index) {
  return raw instanceof PDFDict ? `direct:${index}` : raw.toString();
}

export function isDirectAnnotationIdentity(value) {
  return (
    typeof value === 'string' &&
    (/^direct:(?:0|[1-9]\d*)$/.test(value) || value.trimStart().startsWith('<<'))
  );
}

/** Resolve old serialized dictionary identities only within their immutable
 * page. Identical direct dictionaries had indistinguishable legacy IDs, so
 * reject that ambiguity before stripping or rewriting either occurrence. */
export function legacyAnnotationIdentities(raws, ids = []) {
  const requested = new Set((ids || []).filter((id) => id.trimStart().startsWith('<<'))),
    aliases = new Map();
  if (!requested.size) return aliases;
  raws.forEach((raw, index) => {
    if (!(raw instanceof PDFDict)) return;
    const serialized = raw.toString();
    if (!requested.has(serialized)) return;
    if (aliases.has(serialized))
      throw new Error(
        'An imported direct PDF review identity is ambiguous. The source annotations were not changed.',
      );
    aliases.set(serialized, annotationSourceIdentity(raw, index));
  });
  return aliases;
}

/** Resolve a nonstandard direct IRT/Parent dictionary only when its occurrence
 * in /Annots is unique. Indirect references need no dictionary scan. */
export function annotationIdentityResolver(raws) {
  let aliases;
  return (raw) => {
    if (!(raw instanceof PDFDict)) return raw.toString();
    if (!aliases) {
      aliases = new Map();
      raws.forEach((entry, index) => {
        if (!(entry instanceof PDFDict)) return;
        const serialized = entry.toString();
        aliases.set(
          serialized,
          aliases.has(serialized) ? null : annotationSourceIdentity(entry, index),
        );
      });
    }
    const serialized = raw.toString();
    return aliases.get(serialized) || serialized;
  };
}
