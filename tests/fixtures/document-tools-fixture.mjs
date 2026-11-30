import { PDFDocument, StandardFonts } from 'pdf-lib';

/** Shared source for native browser and host/worker document-tools workflows. */
export async function documentToolsFixture() {
  const pdf = await PDFDocument.create();
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  const first = pdf.addPage([420, 600]);
  first.drawText('Original invoice', { x: 30, y: 550, size: 18, font });
  for (const [text, x, y] of [
    ['Item', 30, 490],
    ['Amount', 230, 490],
    ['Service', 30, 465],
    ['120', 230, 465],
  ])
    first.drawText(text, { x, y, size: 12, font });
  for (const [name, value, y] of [
    ['price', '12', 380],
    ['quantity', '3', 330],
    ['total', '0', 280],
  ]) {
    const field = pdf.getForm().createTextField(name);
    field.setText(value);
    field.addToPage(first, { x: 30, y, width: 180, height: 25 });
  }
  pdf.addPage([420, 600]).drawText('Second source page', { x: 30, y: 550, size: 18, font });
  return new Uint8Array(await pdf.save());
}
