const PROVIDERS = ['google-drive', 'dropbox', 'onedrive'];
const ENVIRONMENT_KEYS = {
  'google-drive': 'PDF_STUDIO_GOOGLE_CLIENT_ID',
  dropbox: 'PDF_STUDIO_DROPBOX_CLIENT_ID',
  onedrive: 'PDF_STUDIO_ONEDRIVE_CLIENT_ID',
};

/** Public registration data only. Credentials never belong in a static deployment. */
export function publicStorageConfiguration(value = {}) {
  if (!value || typeof value !== 'object' || Array.isArray(value))
    throw new Error('Storage configuration must be an object.');
  const result = {};
  for (const id of PROVIDERS) {
    const provider = value[id];
    if (provider == null) continue;
    if (
      typeof provider !== 'object' ||
      Array.isArray(provider) ||
      Object.keys(provider).some((key) => !['clientId', 'tenant', 'redirectUri'].includes(key))
    )
      throw new Error('Storage configuration accepts public registration data only.');
    const clientId = String(provider.clientId || '').trim();
    if (!clientId) continue;
    if (clientId.length > 300 || /[\u0000-\u0020]/.test(clientId))
      throw new Error('Invalid public storage application ID.');
    result[id] = { clientId };
    if (provider.tenant) {
      const tenant = String(provider.tenant).trim();
      if (tenant.length > 254 || !/^[a-zA-Z0-9][a-zA-Z0-9.-]*$/.test(tenant))
        throw new Error('Invalid Microsoft tenant.');
      result[id].tenant = tenant;
    }
    if (provider.redirectUri) result[id].redirectUri = String(provider.redirectUri);
  }
  return result;
}

export function storageConfigurationFromEnvironment(environment = {}) {
  return publicStorageConfiguration(
    Object.fromEntries(
      PROVIDERS.map((id) => [
        id,
        {
          clientId: environment[ENVIRONMENT_KEYS[id]] || '',
          ...(id === 'onedrive'
            ? { tenant: environment.PDF_STUDIO_ONEDRIVE_TENANT || 'common' }
            : {}),
        },
      ]),
    ),
  );
}

export async function loadStorageConfiguration({
  fetchImpl = globalThis.fetch,
  baseURI = globalThis.document?.baseURI,
  override = globalThis.pdfStudioStorageConfig,
} = {}) {
  let deployed = {};
  if (baseURI && fetchImpl) {
    try {
      const response = await fetchImpl(new URL('storage-config.json', baseURI), {
        credentials: 'same-origin',
        cache: 'no-cache',
        signal: AbortSignal.timeout(3000),
      });
      if (response.ok) {
        const text = await response.text();
        if (text.length > 16384) throw new Error('Storage configuration is too large.');
        const data = JSON.parse(text);
        if (data.version === 1) deployed = publicStorageConfiguration(data.providers);
      }
    } catch {
      // Offline startup and hosts without this optional file retain local Projects/Files.
    }
  }
  return { ...deployed, ...publicStorageConfiguration(override || {}) };
}
