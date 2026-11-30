import { Zip, ZipDeflate, ZipPassThrough, deflateSync } from 'fflate';

const CHUNK_BYTES = 256 * 1024;
const PDF_SAMPLE_BYTES = 16 * 1024;
const PDF_SAMPLE_COUNT = 4;
const PDF_MIN_SAVING = 0.05;
const COMPRESSED_TYPES = new Set([
  'application/zip',
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/avif',
  'image/heic',
  'image/heif',
]);

function checkAbort(signal) {
  if (signal?.aborted) throw new DOMException('Project export cancelled.', 'AbortError');
}

async function readChunk(blob, start, end, signal) {
  checkAbort(signal);
  const bytes = new Uint8Array(await blob.slice(start, end).arrayBuffer());
  checkAbort(signal);
  return bytes;
}

/** PDFs can contain either compressed image/stream payloads or large plain
 * vector/text streams. Probe at most 64 KiB, spread across the source, before
 * choosing a codec. Keep the probes for the streaming pass, so every source
 * byte is still read exactly once. Savings are a heuristic, not a size promise. */
async function compressionPlan(blob, signal) {
  const type = blob.type.split(';', 1)[0].trim(),
    samples = [];
  if (COMPRESSED_TYPES.has(type)) return { compress: false, samples };
  if (type !== 'application/pdf') return { compress: true, samples };
  if (!blob.size) return { compress: false, samples };
  const count = Math.min(PDF_SAMPLE_COUNT, Math.ceil(blob.size / PDF_SAMPLE_BYTES)),
    length = Math.min(PDF_SAMPLE_BYTES, Math.floor(blob.size / count));
  let sampled = 0,
    compressed = 0;
  for (let index = 0; index < count; index++) {
    const offset = count === 1 ? 0 : Math.floor(((blob.size - length) * index) / (count - 1)),
      bytes = await readChunk(blob, offset, offset + length, signal);
    samples.push({ offset, bytes });
    sampled += bytes.byteLength;
    compressed += deflateSync(bytes, { level: 1 }).byteLength;
  }
  return { compress: compressed <= sampled * (1 - PDF_MIN_SAVING), samples };
}

/** Archive sources are streamed one bounded chunk at a time. Output chunks
 * become immutable Blob parts immediately, avoiding simultaneous whole-source
 * buffers, one giant compressed Uint8Array, and another final Blob copy. */
export async function packProjectArchive(files, { signal, onProgress, limit } = {}) {
  checkAbort(signal);
  const output = [];
  let failure,
    finished = false,
    emitted = 0,
    consumed = 0;
  const total = files.reduce((sum, file) => sum + file.blob.size, 0),
    archive = new Zip((error, chunk, final) => {
      if (error) failure ||= error;
      if (failure) return;
      emitted += chunk.byteLength;
      if (limit != null && emitted > limit) {
        failure = new Error(
          'The project exceeds the 512 MB save limit. Split it into smaller projects.',
        );
        return;
      }
      if (chunk.byteLength) output.push(new Blob([chunk]));
      finished = final;
    });
  try {
    for (const { name, blob } of files) {
      checkAbort(signal);
      const { compress, samples } = await compressionPlan(blob, signal),
        entry = compress ? new ZipDeflate(name, { level: 1 }) : new ZipPassThrough(name);
      archive.add(entry);
      if (!blob.size) entry.push(new Uint8Array(), true);
      let offset = 0,
        nextSample = 0;
      while (offset < blob.size) {
        checkAbort(signal);
        const sample = samples[nextSample];
        let chunk;
        if (sample?.offset === offset) {
          chunk = sample.bytes;
          samples[nextSample++] = null;
        } else {
          chunk = await readChunk(
            blob,
            offset,
            Math.min(offset + CHUNK_BYTES, sample?.offset ?? blob.size),
            signal,
          );
        }
        entry.push(chunk, offset + chunk.byteLength === blob.size);
        if (failure) throw failure;
        offset += chunk.byteLength;
        consumed += chunk.byteLength;
        onProgress?.(consumed, total);
      }
      if (failure) throw failure;
    }
    checkAbort(signal);
    archive.end();
    if (failure) throw failure;
    // All entries above are synchronous streaming codecs, so their final
    // records and the central directory have been emitted when end returns.
    if (!finished) throw new Error('The project archive did not finish writing.');
    return new Blob(output, { type: 'application/zip' });
  } catch (error) {
    archive.terminate();
    output.length = 0;
    throw error;
  }
}
