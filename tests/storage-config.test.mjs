import test from 'node:test';
import assert from 'node:assert/strict';
import {
  publicStorageConfiguration,
  storageConfigurationFromEnvironment,
  loadStorageConfiguration,
} from '../web/lib/storage-config.js';

test('deployment configuration includes only registered public client IDs', () => {
  const result = storageConfigurationFromEnvironment({
    PDF_STUDIO_GOOGLE_CLIENT_ID: 'google-public-id',
    PDF_STUDIO_DROPBOX_CLIENT_ID: 'dropbox-public-key',
    PDF_STUDIO_ONEDRIVE_CLIENT_ID: 'microsoft-public-id',
    PDF_STUDIO_ONEDRIVE_TENANT: 'consumers',
    UNRELATED_SECRET: 'must-not-be-shipped',
  });
  assert.deepEqual(result, {
    'google-drive': { clientId: 'google-public-id' },
    dropbox: { clientId: 'dropbox-public-key' },
    onedrive: { clientId: 'microsoft-public-id', tenant: 'consumers' },
  });
  assert.throws(() =>
    publicStorageConfiguration({ dropbox: { clientId: 'x', clientSecret: 'secret' } }),
  );
  assert.throws(() =>
    publicStorageConfiguration({ onedrive: { clientId: 'x', tenant: 'https://elsewhere.test' } }),
  );
});

test('optional deployment configuration merges explicit host configuration and tolerates offline startup', async () => {
  const baseURI = 'https://example.com/PdfStudio/';
  const result = await loadStorageConfiguration({
    baseURI,
    fetchImpl: async (url, options) => {
      assert.equal(url.href, 'https://example.com/PdfStudio/storage-config.json');
      assert.equal(options.credentials, 'same-origin');
      return new Response(
        JSON.stringify({
          version: 1,
          providers: {
            dropbox: { clientId: 'deployed' },
            onedrive: { clientId: 'microsoft', tenant: 'common' },
          },
        }),
      );
    },
    override: { dropbox: { clientId: 'embedded' } },
  });
  assert.equal(result.dropbox.clientId, 'embedded');
  assert.equal(result.onedrive.clientId, 'microsoft');
  assert.deepEqual(
    await loadStorageConfiguration({
      baseURI,
      fetchImpl: async () => {
        throw new Error('offline');
      },
    }),
    {},
  );
  assert.deepEqual(
    await loadStorageConfiguration({
      baseURI,
      fetchImpl: async () => new Response('<html>not configured</html>'),
    }),
    {},
  );
});
