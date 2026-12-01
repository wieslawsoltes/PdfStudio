import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';

/** Eight authored scan pages: two three-page documents, each followed by a
 * genuinely blank separator. Duplex acquisition can put all fronts first,
 * followed by backs in reverse order, while preserving visible page labels. */
export async function workflowPdfFixture({ manualDuplex = false } = {}) {
  const pdf = await PDFDocument.create();
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  const order = manualDuplex ? [1, 3, 5, 7, 8, 6, 4, 2] : [1, 2, 3, 4, 5, 6, 7, 8];
  for (const logical of order) {
    const page = pdf.addPage([420, 594]);
    if (logical === 4 || logical === 8) continue;
    const group = logical <= 3 ? 'A' : 'B';
    const number = logical <= 3 ? logical : logical - 4;
    page.drawText(`Document ${group} - page ${number} of 3`, { x: 32, y: 548, size: 20, font });
    page.drawText(`Reading order ${logical}`, { x: 32, y: 520, size: 12, font });
    page.drawText('Review page edges, order, and small text before saving.', {
      x: 32,
      y: 480,
      size: 10,
      font,
    });
    for (let row = 0; row < 12; row++) {
      page.drawText(`Item ${row + 1} - source ${group}${number} - amount ${number * 10 + row}.00`, {
        x: 32,
        y: 440 - row * 24,
        size: 11,
        font,
      });
      page.drawLine({
        start: { x: 32, y: 432 - row * 24 },
        end: { x: 388, y: 432 - row * 24 },
        thickness: 0.3,
        color: rgb(0.7, 0.7, 0.7),
      });
    }
  }
  return new Uint8Array(await pdf.save());
}
