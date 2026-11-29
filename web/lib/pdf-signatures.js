/** Certificate-signer integration. The external signer receives the exact PDF
 * ByteRange digest and returns detached DER CMS. Private keys never enter Pdf Studio.
 * CMS certificate trust, timestamps and revocation validation belong to that signer. */
export class PdfSignatureService {
  constructor(processor) {
    this.processor = processor;
  }
  async prepare(bytes, options = {}, { signal } = {}) {
    if (signal?.aborted) throw new DOMException('Signing cancelled.', 'AbortError');
    const result = await this.processor.request('signature-prepare', { bytes, options });
    let live = true;
    const dispose = () => signal?.removeEventListener('abort', aborted);
    const cancel = async () => {
      if (!live) return;
      live = false;
      dispose();
      await this.processor.request('signature-cancel', { signatureId: result.signatureId });
    };
    const aborted = () => {
      void cancel().catch(() => {});
    };
    signal?.addEventListener('abort', aborted, { once: true });
    if (signal?.aborted) {
      await cancel();
      throw new DOMException('Signing cancelled.', 'AbortError');
    }
    return {
      digest: result.digest,
      algorithm: 'SHA-256',
      byteRange: result.byteRange,
      preparedBytes: result.preparedBytes,
      reservedBytes: result.reservedBytes,
      cancel,
      complete: async (cms) => {
        if (!live) throw new Error('This signing reservation has finished or was cancelled.');
        live = false;
        dispose();
        const output = await this.processor.request('signature-complete', {
          signatureId: result.signatureId,
          cms,
        });
        return new Blob([output.bytes], { type: 'application/pdf' });
      },
    };
  }
}
