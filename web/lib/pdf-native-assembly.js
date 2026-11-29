export const MAX_NATIVE_ASSEMBLY_BYTES = 256 * 1024 * 1024;

/** Stream source PDFs through one bounded native editor session. Project assets
 * and history are unchanged until the caller chooses where to save the result. */
export async function assembleNativePages(document, assets, processor, onProgress = () => {}) {
  if (!document.pages.length) throw new Error('Choose at least one PDF page to save.');
  const groups = new Map();
  for (const page of document.pages) {
    if (!page.pdfSourceId || !Number.isSafeInteger(page.pdfPage) || page.pdfPage < 0)
      throw new Error('Native assembly requires original PDF page references.');
    if (!groups.has(page.pdfSourceId)) groups.set(page.pdfSourceId, new Set());
    groups.get(page.pdfSourceId).add(page.pdfPage);
  }
  const indices = new Map();
  let assemblyId = null,
    count = 0,
    sourceIndex = 0,
    sourceBytes = 0;
  try {
    for (const [sourceId, selected] of groups) {
      const pages = [...selected];
      onProgress(
        `Preserving PDF source ${++sourceIndex} of ${groups.size}`,
        (sourceIndex - 1) / groups.size,
      );
      const source = await assets.get(sourceId);
      if (
        !Number.isSafeInteger(source.size) ||
        source.size < 1 ||
        sourceBytes + source.size > MAX_NATIVE_ASSEMBLY_BYTES
      )
        throw new Error('Native PDF assembly supports up to 256 MB of source files per export.');
      sourceBytes += source.size;
      const bytes = new Uint8Array(await source.arrayBuffer());
      const result = await processor.request(
        assemblyId == null ? 'pdf-native-begin' : 'pdf-native-merge',
        {
          assemblyId,
          bytes,
          pages,
        },
      );
      if (assemblyId == null) assemblyId = result.assemblyId;
      if (!Number.isSafeInteger(assemblyId) || result.pageCount !== count + pages.length)
        throw new Error('The native PDF assembly returned an inconsistent page count.');
      indices.set(sourceId, new Map(pages.map((page, index) => [page, count + index])));
      count += pages.length;
    }
    const pages = document.pages.map((page) => indices.get(page.pdfSourceId).get(page.pdfPage));
    const result = await processor.request('pdf-native-finish', { assemblyId, pages });
    assemblyId = null;
    if (
      !(result.bytes instanceof Uint8Array) ||
      result.info?.pages?.length !== document.pages.length
    )
      throw new Error('The assembled PDF does not match the selected pages.');
    return result;
  } finally {
    if (assemblyId != null)
      await processor.request('pdf-native-abort', { assemblyId }).catch(() => {});
  }
}
