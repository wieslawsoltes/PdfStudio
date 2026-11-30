/** Standalone font container services: no PDF session and no retained file bytes. */
export function createFontDispatcher(engine) {
  return async (operation, data) => {
    const bytes = new Uint8Array(data.bytes || []);
    if (!bytes.byteLength || bytes.byteLength > 32 * 1024 * 1024)
      throw new Error('Choose a font file between 1 byte and 32 MB.');
    if (operation === 'font-container-inspect') {
      const info = JSON.parse(engine.inspectFontContainer(bytes));
      if (!Array.isArray(info.faces) || !info.faces.length || info.faces.length > 256)
        throw new Error('The font container has no supported face inventory.');
      return info;
    }
    if (operation === 'font-container-extract') {
      if (!Number.isSafeInteger(data.index) || data.index < 0 || data.index >= 256)
        throw new Error('Choose a valid font face index.');
      const normalized = engine.extractFontFace(bytes, data.index);
      if (
        !(normalized instanceof Uint8Array) ||
        !normalized.byteLength ||
        normalized.byteLength > 32 * 1024 * 1024
      )
        throw new Error('The extracted font exceeds the 32 MB program limit.');
      return { bytes: normalized };
    }
    throw new Error('Unknown font container operation.');
  };
}
