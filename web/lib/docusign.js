import catalog from '../../crates/pdf-studio-docusign/api/esignature-v2.1.json' with { type: 'json' };
import { validateSigningField, validateSigningRecipients } from './signing-composer.js';

export const DOCUSIGN_API = catalog;
export const DOCUSIGN_CAPABILITIES = Object.freeze({
  provider: 'docusign',
  apiVersion: 'v2.1',
  apiOperationCount: catalog.operationCount,
  publicPkce: true,
  clientSecretRequired: false,
  drafts: true,
  remoteSigning: true,
  embeddedSigning: true,
  templates: true,
  corrections: true,
  auditEvents: true,
  certificateDownload: true,
  accountEntitlements: 'not-verified',
  requiresAccountEntitlement: [
    'bulk-send',
    'identity-verification',
    'qualified-signatures',
    'payments',
    'notary',
  ],
  setupRequirements: [
    'public-integration-key',
    'registered-redirect-uri',
    'registered-cors-origin',
    'signature-and-cors-scopes',
  ],
});

const CONFIG_KEY = 'pdf-studio.docusign.config.v1';
const MAX_RESPONSE_BYTES = 256 * 1024 * 1024;
const encoder = new TextEncoder();
const textDecoder = new TextDecoder();
const base64url = (bytes) =>
  bytesBase64(bytes).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');

export class DocuSignError extends Error {
  constructor(code, message, details = {}) {
    super(message, details.cause ? { cause: details.cause } : undefined);
    this.name = 'DocuSignError';
    this.code = code;
    this.kind = code;
    Object.assign(this, details);
  }
}
const invalid = (message) => new DocuSignError('invalid', message);
const cancelled = () => new DocuSignError('cancelled', 'The signing operation was cancelled.');
const checkSignal = (signal) => {
  if (signal?.aborted) throw cancelled();
};

function bytesBase64(bytes) {
  let binary = '';
  for (let offset = 0; offset < bytes.length; offset += 32768)
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 32768));
  return btoa(binary);
}
function emailValid(email) {
  return (
    typeof email === 'string' &&
    /^[^\s@]+@[^\s@]+$/.test(email) &&
    !/[\u0000-\u001f\u007f]/.test(email)
  );
}
function tokenValid(token) {
  return typeof token === 'string' && /^[\x21-\x7e]+$/.test(token);
}

export function docuSignOAuthOrigin(environment = 'demo') {
  if (!['demo', 'production'].includes(environment))
    throw invalid('Choose demo or production for the DocuSign environment.');
  return environment === 'production'
    ? 'https://account.docusign.com'
    : 'https://account-d.docusign.com';
}

export function validateDocuSignBaseUri(value) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw invalid('DocuSign returned an invalid account base URI.');
  }
  if (
    url.protocol !== 'https:' ||
    url.port ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    !/(^|\.)docusign\.(net|com)$/.test(url.hostname) ||
    !['/', '/restapi', '/restapi/'].includes(url.pathname)
  )
    throw invalid(
      'The account endpoint must be an HTTPS DocuSign base_uri returned by authenticated UserInfo.',
    );
  return `${url.origin}/restapi`;
}

function publicConfiguration(config, baseURI) {
  if (config?.clientSecret)
    throw invalid('Browser signing uses a public client ID and PKCE. Never enter a client secret.');
  const clientId = String(config?.clientId || '').trim();
  if (!clientId || /[\u0000-\u001f\u007f]/.test(clientId))
    throw new DocuSignError('not_configured', 'Enter your DocuSign public integration key first.');
  const environment = config.environment || 'demo';
  docuSignOAuthOrigin(environment);
  let base, redirect;
  try {
    base = new URL(baseURI);
    redirect = new URL(config.redirectUri || 'oauth-callback.html', base);
  } catch {
    throw invalid('An application URL and registered OAuth callback are required.');
  }
  if (
    redirect.origin !== base.origin ||
    redirect.search ||
    redirect.hash ||
    redirect.username ||
    redirect.password ||
    (redirect.protocol !== 'https:' &&
      !(
        redirect.protocol === 'http:' &&
        ['localhost', '127.0.0.1', '[::1]'].includes(redirect.hostname)
      ))
  )
    throw invalid(
      'The signing OAuth callback must use this application’s origin, HTTPS (or loopback HTTP), and no query or fragment.',
    );
  return { clientId, environment, redirectUri: redirect.href };
}

export async function createSigningPkce(cryptoImpl = globalThis.crypto) {
  if (!cryptoImpl?.getRandomValues || !cryptoImpl?.subtle)
    throw new DocuSignError(
      'unsupported',
      'Signing authentication requires Web Crypto in a secure browser context.',
    );
  const verifier = base64url(cryptoImpl.getRandomValues(new Uint8Array(48)));
  const challenge = base64url(
    new Uint8Array(await cryptoImpl.subtle.digest('SHA-256', encoder.encode(verifier))),
  );
  return { verifier, challenge };
}

/** Complete official route catalog, including binary and multipart request bodies. */
export function planDocuSignOperation(
  baseUri,
  accountId,
  operationId,
  { path = {}, query = {}, body, contentType, headers = {} } = {},
) {
  const base = validateDocuSignBaseUri(baseUri);
  const operation = Object.hasOwn(catalog.operations, operationId)
    ? catalog.operations[operationId]
    : null;
  if (!operation) throw invalid(`Unknown DocuSign operation: ${operationId}`);
  const parameters = { accountId, ...path };
  let route = operation.path;
  for (const parameter of operation.parameters) {
    if (parameter.in === 'path') {
      const value = String(parameters[parameter.name] ?? '');
      if (!value || value === '.' || value === '..' || /[\u0000-\u001f\u007f]/.test(value))
        throw invalid(`Missing or invalid path parameter: ${parameter.name}`);
      route = route.replaceAll(
        `{${parameter.name}}`,
        encodeURIComponent(value).replace(
          /[!'()*]/g,
          (char) => `%${char.charCodeAt(0).toString(16).toUpperCase()}`,
        ),
      );
    } else if (parameter.required && parameter.in === 'query' && query[parameter.name] == null) {
      throw invalid(`Missing query parameter: ${parameter.name}`);
    } else if (parameter.required && parameter.in === 'body' && body == null)
      throw invalid('This DocuSign operation requires a request body.');
  }
  if (
    /[{}]/.test(route) ||
    !(route === '/v2.1' || route === '/service_information' || route.startsWith('/v2.1/'))
  )
    throw invalid('The DocuSign operation path is incomplete.');
  const url = new URL(`${base}${route}`);
  for (const [key, value] of Object.entries(query)) {
    if (value == null) continue;
    if (Array.isArray(value)) {
      const parameter = operation.parameters.find(
        (item) => item.in === 'query' && item.name === key,
      );
      if (parameter?.collectionFormat === 'multi')
        for (const item of value) url.searchParams.append(key, String(item));
      else url.searchParams.set(key, value.join(','));
    } else if (typeof value === 'object')
      throw invalid(`Query parameter ${key} must be a scalar or array.`);
    else url.searchParams.set(key, String(value));
  }
  const requestHeaders = { Accept: operation.produces[0] || 'application/json' };
  for (const [key, value] of Object.entries(headers)) {
    if (
      !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(key) ||
      /[\r\n]/.test(String(value)) ||
      ['authorization', 'cookie', 'host', 'origin', 'content-length'].includes(key.toLowerCase())
    )
      throw invalid('Authentication and transport headers are managed by the signing client.');
    requestHeaders[key] = String(value);
  }
  let encodedBody = body;
  if (
    body != null &&
    typeof body === 'object' &&
    !(body instanceof ArrayBuffer) &&
    !ArrayBuffer.isView(body) &&
    !(typeof Blob !== 'undefined' && body instanceof Blob) &&
    !(typeof FormData !== 'undefined' && body instanceof FormData)
  ) {
    encodedBody = JSON.stringify(body);
    requestHeaders['Content-Type'] = 'application/json';
  }
  if (contentType) {
    if (/[\r\n]/.test(contentType)) throw invalid('Invalid content type.');
    requestHeaders['Content-Type'] = contentType;
  }
  return { url: url.href, method: operation.method, headers: requestHeaders, body: encodedBody };
}

/** Build a draft; no service call or notification occurs. Fields are placed in sender view if omitted. */
export function docuSignTabsFromFields(fields, { recipientId, documentId = '1', pageCount } = {}) {
  if (!String(recipientId ?? '').trim() || !String(documentId ?? '').trim())
    throw invalid('Signing fields need recipient and document IDs.');
  if (fields != null && !Array.isArray(fields)) throw invalid('Signing fields must be an array.');
  const kinds = {
    signature: 'signHereTabs',
    initials: 'initialHereTabs',
    dateSigned: 'dateSignedTabs',
    name: 'fullNameTabs',
    email: 'emailAddressTabs',
    text: 'textTabs',
    checkbox: 'checkboxTabs',
    company: 'companyTabs',
    title: 'titleTabs',
  };
  const tabs = {};
  for (const field of fields || []) {
    try {
      validateSigningField(field, { pageCount });
    } catch (error) {
      throw invalid(error.message);
    }
    const tab = {
      documentId: String(documentId),
      recipientId: String(recipientId),
      tabLabel: field.label || '',
    };
    // The provider uses optional for signature/initials and selected for checkboxes.
    // Sending required/value for these tabs silently loses the caller's intent.
    if (['signature', 'initials'].includes(field.kind)) tab.optional = String(!field.required);
    else if (['text', 'checkbox', 'company', 'title'].includes(field.kind))
      tab.required = String(field.required);
    if (field.value !== '' && field.value != null)
      tab[field.kind === 'checkbox' ? 'selected' : 'value'] = String(field.value);
    if (field.placement === 'page') {
      tab.pageNumber = String(Number(field.page));
      tab.xPosition = String(Math.round(Number(field.x)));
      tab.yPosition = String(Math.round(Number(field.y)));
      for (const key of ['width', 'height'])
        if (field[key] != null && String(field[key]).trim() !== '')
          tab[key] = String(Math.max(1, Math.round(Number(field[key]))));
    } else {
      Object.assign(tab, {
        anchorString: field.anchor,
        anchorUnits: 'inches',
        anchorXOffset: String(Number(field.xOffset) / 72),
        anchorYOffset: String(Number(field.yOffset) / 72),
        anchorIgnoreIfNotPresent: 'false',
      });
    }
    (tabs[kinds[field.kind]] ||= []).push(tab);
  }
  return tabs;
}

export function envelopeFromPdf({
  bytes,
  name = 'Document.pdf',
  subject = 'Please review and sign',
  message = '',
  recipients = [],
  pageCount,
}) {
  const data =
    bytes instanceof Uint8Array
      ? bytes
      : bytes instanceof ArrayBuffer
        ? new Uint8Array(bytes)
        : null;
  if (
    !data?.length ||
    data.length > 100 * 1024 * 1024 ||
    !textDecoder.decode(data.subarray(0, 1024)).includes('%PDF-')
  )
    throw invalid('Choose a valid PDF document up to 100 MiB for signing.');
  if (!Array.isArray(recipients)) throw invalid('Signing recipients must be an array.');
  const normalized = recipients.map((recipient, index) => ({
    ...recipient,
    recipientId: String(recipient.recipientId ?? index + 1),
    name: String(recipient.name || '').trim(),
    email: String(recipient.email || '').trim(),
    role: recipient.role || 'signer',
    routingOrder: String(recipient.routingOrder ?? index + 1),
    fields: recipient.fields || [],
  }));
  try {
    validateSigningRecipients(normalized, { pageCount });
  } catch (error) {
    throw invalid(error.message);
  }
  const definition = {
    emailSubject: String(subject).trim(),
    emailBlurb: String(message),
    status: 'created',
    documents: [
      {
        documentBase64: bytesBase64(data),
        name: String(name || 'Document.pdf'),
        fileExtension: 'pdf',
        documentId: '1',
      },
    ],
    recipients: {},
  };
  const roles = {
    signer: 'signers',
    carbonCopy: 'carbonCopies',
    certifiedDelivery: 'certifiedDeliveries',
  };
  for (const recipient of normalized) {
    const tabs = structuredClone(recipient.tabs || {});
    for (const [kind, fields] of Object.entries(
      docuSignTabsFromFields(recipient.fields, { recipientId: recipient.recipientId, pageCount }),
    )) {
      if (tabs[kind] != null && !Array.isArray(tabs[kind]))
        throw invalid('Signing tabs must be arrays.');
      tabs[kind] = [...(tabs[kind] || []), ...fields];
    }
    (definition.recipients[roles[recipient.role]] ||= []).push({
      recipientId: recipient.recipientId,
      name: recipient.name,
      email: recipient.email,
      routingOrder: recipient.routingOrder,
      ...(recipient.clientUserId != null ? { clientUserId: String(recipient.clientUserId) } : {}),
      ...(Object.keys(tabs).length ? { tabs } : {}),
      ...(recipient.identityVerification
        ? { identityVerification: structuredClone(recipient.identityVerification) }
        : {}),
    });
  }
  validateEnvelope(definition);
  return definition;
}

export function validateEnvelope(definition) {
  if (!definition || typeof definition !== 'object')
    throw invalid('An envelope definition is required.');
  const subject = String(definition.emailSubject || '').trim();
  if (!subject || [...subject].length > 100)
    throw invalid('Enter a signing subject of 1–100 characters.');
  if (
    !definition.documents?.length &&
    !definition.templateId &&
    !definition.compositeTemplates?.length
  )
    throw invalid('An envelope needs documents or a template.');
  const documentIds = new Set();
  for (const document of definition.documents || []) {
    if (
      !document.documentId ||
      documentIds.has(String(document.documentId)) ||
      !document.name ||
      !document.documentBase64
    )
      throw invalid('Signing documents need content, names, and unique document IDs.');
    documentIds.add(String(document.documentId));
  }
  const ids = new Set();
  for (const [role, recipients] of Object.entries(definition.recipients || {})) {
    if (!Array.isArray(recipients)) continue;
    for (const recipient of recipients) {
      if (!recipient.recipientId || ids.has(String(recipient.recipientId)))
        throw invalid('Every recipient needs a unique ID.');
      ids.add(String(recipient.recipientId));
      if (
        !['inPersonSigners', 'notaries'].includes(role) &&
        (!recipient.name?.trim() || !emailValid(recipient.email))
      )
        throw invalid('Every recipient needs a name and valid email address.');
      if (
        recipient.routingOrder != null &&
        (!/^\d+$/.test(String(recipient.routingOrder)) || Number(recipient.routingOrder) < 1)
      )
        throw invalid('Recipient routing order must be positive.');
      if (recipient.clientUserId != null && !String(recipient.clientUserId).trim())
        throw invalid('Embedded recipients need an authenticated app user ID.');
    }
  }
  return definition;
}

/**
 * Browser public-ACG adapter. Only public configuration is persisted. Access tokens,
 * refresh tokens, outstanding state and PKCE verifiers stay in this instance's memory.
 * CORS origin and redirect URI must be registered on the user's integration key.
 */
export class DocuSignClient {
  #config = null;
  #session = null;
  #accounts = [];
  #accountId = null;
  #pending = null;
  #refreshing = null;
  #generation = 0;

  constructor({
    fetchImpl = globalThis.fetch,
    windowImpl = globalThis.window,
    cryptoImpl = globalThis.crypto,
    storage,
    baseURI = globalThis.document?.baseURI || globalThis.location?.href,
    onChange = () => {},
    now = () => Date.now(),
  } = {}) {
    this.fetch = fetchImpl;
    this.window = windowImpl;
    this.crypto = cryptoImpl;
    this.baseURI = baseURI;
    this.onChange = onChange;
    this.now = now;
    try {
      this.storage = storage === undefined ? globalThis.localStorage : storage;
    } catch {
      this.storage = null;
    }
    try {
      const saved = this.storage?.getItem(CONFIG_KEY);
      if (saved) this.#config = publicConfiguration(JSON.parse(saved), this.baseURI);
    } catch {
      /* Invalid or obsolete public settings do not block local editing. */
    }
  }
  configuration() {
    return this.#config
      ? { ...this.#config }
      : {
          clientId: '',
          environment: 'demo',
          redirectUri: this.baseURI ? new URL('oauth-callback.html', this.baseURI).href : '',
        };
  }
  configure(config) {
    const validated = publicConfiguration(config, this.baseURI);
    if (JSON.stringify(validated) !== JSON.stringify(this.#config)) this.disconnect();
    this.#config = validated;
    try {
      this.storage?.setItem(CONFIG_KEY, JSON.stringify(validated));
    } catch {
      /* Private browsing can disable persistence. */
    }
    this.#changed();
    return this.snapshot();
  }
  snapshot() {
    return {
      configured: !!this.#config,
      connected:
        !!this.#session &&
        this.#session.expiresAt > this.now() + 30000 &&
        this.#accounts.length > 0,
      connecting: !!this.#pending,
      environment: this.#config?.environment || 'demo',
      accountId: this.#accountId,
      accounts: this.#accounts.map((account) => ({ ...account })),
      expiresAt: this.#session?.expiresAt || null,
      capabilities: DOCUSIGN_CAPABILITIES,
    };
  }
  #changed() {
    this.onChange(this.snapshot());
  }
  disconnect() {
    this.#generation++;
    this.#pending?.cancel();
    this.#session = null;
    this.#accounts = [];
    this.#accountId = null;
    this.#refreshing = null;
    this.#changed();
  }
  selectAccount(accountId) {
    if (!this.#accounts.some((account) => account.accountId === accountId))
      throw invalid('Select an account returned by the current DocuSign sign-in.');
    this.#accountId = accountId;
    this.#changed();
    return this.snapshot();
  }
  connect({ signal } = {}) {
    checkSignal(signal);
    if (!this.#config)
      throw new DocuSignError(
        'not_configured',
        'Configure a public DocuSign integration key before connecting.',
      );
    if (!this.window?.open)
      throw new DocuSignError('unsupported', 'DocuSign sign-in requires a browser popup.');
    this.disconnect();
    const config = { ...this.#config };
    const generation = this.#generation;
    // This must happen before the first digest/await for Safari transient activation.
    const popup = this.window.open('about:blank', '_blank', 'popup,width=540,height=760');
    if (!popup)
      throw new DocuSignError('popup_blocked', 'Allow the sign-in popup and choose Connect again.');
    return new Promise((resolve, reject) => {
      let finished = false,
        state = '',
        verifier = '',
        timeout,
        poll;
      const controller = new AbortController();
      const expiresAt = this.now() + 5 * 60 * 1000;
      const finish = (error) => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        clearInterval(poll);
        this.window.removeEventListener('message', receive);
        signal?.removeEventListener('abort', abort);
        this.#pending = null;
        try {
          popup.close();
        } catch {
          /* Popup may already be closed. */
        }
        this.#changed();
        if (error) {
          controller.abort();
          reject(error);
        } else resolve(this.snapshot());
      };
      const abort = () => finish(cancelled());
      const receive = async (event) => {
        if (
          finished ||
          event.origin !== new URL(config.redirectUri).origin ||
          event.source !== popup ||
          event.data?.type !== 'pdf-studio-storage-oauth' ||
          !state ||
          event.data.state !== state
        )
          return;
        if (this.now() > expiresAt)
          return finish(
            new DocuSignError('auth_failed', 'The sign-in request expired. Choose Connect again.'),
          );
        state = ''; // Consume state before any await; callbacks cannot be replayed.
        clearInterval(poll);
        if (event.data.error)
          return finish(new DocuSignError('auth_denied', 'DocuSign access was not authorized.'));
        if (typeof event.data.code !== 'string' || !event.data.code)
          return finish(
            new DocuSignError('auth_failed', 'DocuSign returned no authorization code.'),
          );
        try {
          const data = await this.#oauthPost(
            config,
            new URLSearchParams({
              grant_type: 'authorization_code',
              client_id: config.clientId,
              redirect_uri: config.redirectUri,
              code: event.data.code,
              code_verifier: verifier,
            }),
            controller.signal,
          );
          const session = this.#parseToken(data);
          const response = await this.#fetch(
            `${docuSignOAuthOrigin(config.environment)}/oauth/userinfo`,
            { headers: { Authorization: `Bearer ${session.token}` }, signal: controller.signal },
          );
          const user = await this.#decode(response);
          const accounts = this.#parseAccounts(user);
          if (finished || generation !== this.#generation) return;
          this.#session = session;
          this.#accounts = accounts;
          this.#accountId = (
            accounts.find((account) => account.isDefault) || accounts[0]
          ).accountId;
          finish();
        } catch (error) {
          finish(controller.signal.aborted ? cancelled() : error);
        }
      };
      this.#pending = { cancel: abort };
      this.window.addEventListener('message', receive);
      signal?.addEventListener('abort', abort, { once: true });
      timeout = setTimeout(
        () =>
          finish(
            new DocuSignError('auth_failed', 'DocuSign sign-in timed out. Choose Connect again.'),
          ),
        5 * 60 * 1000,
      );
      poll = setInterval(() => {
        if (popup.closed) finish(cancelled());
      }, 400);
      this.#changed();
      void (async () => {
        try {
          const pkce = await createSigningPkce(this.crypto);
          if (finished) return;
          verifier = pkce.verifier;
          state = base64url(this.crypto.getRandomValues(new Uint8Array(32)));
          const url = new URL(`${docuSignOAuthOrigin(config.environment)}/oauth/auth`);
          for (const [key, value] of Object.entries({
            client_id: config.clientId,
            redirect_uri: config.redirectUri,
            response_type: 'code',
            scope: 'signature cors',
            state,
            code_challenge: pkce.challenge,
            code_challenge_method: 'S256',
          }))
            url.searchParams.set(key, value);
          popup.location.href = url.href;
        } catch (error) {
          finish(error);
        }
      })();
    });
  }
  #parseToken(data) {
    const seconds = Number(data.expires_in);
    if (
      !tokenValid(data.access_token) ||
      data.token_type?.toLowerCase() !== 'bearer' ||
      !Number.isSafeInteger(seconds) ||
      seconds <= 0
    )
      throw new DocuSignError('auth_failed', 'DocuSign returned an invalid token or expiration.');
    return {
      token: data.access_token,
      refreshToken: tokenValid(data.refresh_token) ? data.refresh_token : null,
      expiresAt: this.now() + seconds * 1000,
    };
  }
  #parseAccounts(user) {
    if (!Array.isArray(user.accounts) || !user.accounts.length)
      throw new DocuSignError('no_account', 'This DocuSign login has no eSignature account.');
    const ids = new Set();
    return user.accounts.map((account) => {
      if (
        typeof account.account_id !== 'string' ||
        !account.account_id ||
        ids.has(account.account_id)
      )
        throw new DocuSignError('auth_failed', 'DocuSign returned invalid account information.');
      ids.add(account.account_id);
      return {
        accountId: account.account_id,
        name: String(account.account_name || 'DocuSign account'),
        baseUri: validateDocuSignBaseUri(account.base_uri),
        isDefault: account.is_default === true || account.is_default === 'true',
      };
    });
  }
  async #oauthPost(config, body, signal) {
    const response = await this.#fetch(`${docuSignOAuthOrigin(config.environment)}/oauth/token`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body,
      signal,
    });
    return this.#decode(response);
  }
  async #token(signal) {
    checkSignal(signal);
    if (!this.#session)
      throw new DocuSignError('auth_required', 'Connect your DocuSign account first.');
    if (this.#session.expiresAt > this.now() + 30000) return this.#session.token;
    if (!this.#session.refreshToken)
      throw new DocuSignError(
        'auth_required',
        'Your DocuSign session expired. Choose Connect again.',
      );
    if (!this.#refreshing) {
      const generation = this.#generation,
        refreshToken = this.#session.refreshToken;
      this.#refreshing = (async () => {
        try {
          const data = await this.#oauthPost(
            this.#config,
            new URLSearchParams({
              grant_type: 'refresh_token',
              client_id: this.#config.clientId,
              refresh_token: refreshToken,
            }),
            signal,
          );
          if (generation !== this.#generation) throw cancelled();
          this.#session = this.#parseToken(data);
          this.#session.refreshToken ||= refreshToken;
          this.#changed();
          return this.#session.token;
        } catch (error) {
          if (generation === this.#generation && error.code !== 'cancelled') {
            this.#session = null;
            this.#changed();
          }
          throw error;
        } finally {
          if (generation === this.#generation) this.#refreshing = null;
        }
      })();
    }
    const token = await this.#refreshing;
    checkSignal(signal);
    return token;
  }
  async #fetch(url, options = {}) {
    checkSignal(options.signal);
    try {
      return await this.fetch(url, {
        ...options,
        credentials: 'omit',
        mode: 'cors',
        redirect: 'error',
        referrerPolicy: 'no-referrer',
      });
    } catch (error) {
      if (options.signal?.aborted || error?.name === 'AbortError') throw cancelled();
      throw new DocuSignError(
        'network',
        'DocuSign could not be reached. Check your connection, registered CORS origin, and OAuth CORS setting.',
        { cause: error },
      );
    }
  }
  async #decode(response, responseType = 'json') {
    const limit = responseType === 'bytes' ? MAX_RESPONSE_BYTES : 32 * 1024 * 1024;
    const size = Number(response.headers?.get('content-length') || 0);
    if (size > limit)
      throw new DocuSignError(
        'response_too_large',
        'The DocuSign response exceeds the download limit.',
      );
    let bytes;
    if (response.body?.getReader) {
      const reader = response.body.getReader(),
        chunks = [];
      let total = 0;
      try {
        while (true) {
          const { value, done } = await reader.read();
          if (done) break;
          total += value.length;
          if (total > limit) {
            await reader.cancel();
            throw new DocuSignError(
              'response_too_large',
              'The DocuSign response exceeds the download limit.',
            );
          }
          chunks.push(value);
        }
      } finally {
        reader.releaseLock();
      }
      bytes = new Uint8Array(total);
      let offset = 0;
      for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.length;
      }
    } else bytes = new Uint8Array(await response.arrayBuffer());
    if (bytes.length > limit)
      throw new DocuSignError(
        'response_too_large',
        'The DocuSign response exceeds the download limit.',
      );
    let data = null;
    if (!response.ok || responseType === 'json') {
      try {
        data = bytes.length ? JSON.parse(textDecoder.decode(bytes)) : {};
      } catch {
        if (response.ok)
          throw new DocuSignError('invalid_response', 'DocuSign returned invalid JSON.');
      }
    }
    if (!response.ok)
      throw new DocuSignError(
        data?.errorCode || data?.error || `http_${response.status}`,
        String(data?.message || data?.error_description || 'DocuSign request failed.').slice(
          0,
          2000,
        ),
        {
          status: response.status,
          retryAfterSeconds: Number(response.headers?.get('retry-after')) || null,
          traceToken: response.headers?.get('x-docusign-tracetoken') || null,
        },
      );
    if (responseType === 'bytes') {
      const disposition = response.headers?.get('content-disposition') || '';
      const candidate =
        disposition.match(/filename\*?=(?:UTF-8''|["'])?([^"';]+)/i)?.[1] || 'Document.pdf';
      let filename = candidate;
      try {
        filename = decodeURIComponent(candidate);
      } catch {
        /* Use the literal provider filename. */
      }
      return {
        bytes,
        contentType: response.headers?.get('content-type') || 'application/pdf',
        filename: filename.replace(/[\\/\u0000-\u001f\u007f]/g, '_').slice(0, 180),
      };
    }
    return data;
  }
  async invoke(
    operationId,
    { path = {}, query = {}, body, contentType, headers, responseType = 'json', signal } = {},
  ) {
    if (!['json', 'bytes'].includes(responseType))
      throw invalid('Choose a JSON or binary API response.');
    const generation = this.#generation,
      accountId = this.#accountId;
    const token = await this.#token(signal);
    if (generation !== this.#generation || accountId !== this.#accountId) throw cancelled();
    const account = this.#accounts.find((item) => item.accountId === this.#accountId);
    if (!account)
      throw new DocuSignError('no_account', 'Select a DocuSign account before using the API.');
    const request = planDocuSignOperation(account.baseUri, account.accountId, operationId, {
      path,
      query,
      body,
      contentType,
      headers,
    });
    const response = await this.#fetch(request.url, {
      method: request.method,
      headers: { ...request.headers, Authorization: `Bearer ${token}` },
      body: request.body,
      signal,
    });
    const data = await this.#decode(response, responseType);
    if (generation !== this.#generation || accountId !== this.#accountId) throw cancelled();
    return data;
  }
  listEnvelopes({
    fromDate = new Date(this.now() - 30 * 86400000).toISOString(),
    status,
    count = 50,
    startPosition,
    signal,
  } = {}) {
    return this.invoke('Envelopes_GetEnvelopes', {
      query: { from_date: fromDate, status, count, start_position: startPosition },
      signal,
    });
  }
  getEnvelope(envelopeId, options = {}) {
    return this.invoke('Envelopes_GetEnvelope', { ...options, path: { envelopeId } });
  }
  createDraft(definition, options = {}) {
    validateEnvelope(definition);
    return this.invoke('Envelopes_PostEnvelopes', {
      ...options,
      body: { ...definition, status: 'created' },
    });
  }
  sendDraft(envelopeId, options = {}) {
    return this.invoke('Envelopes_PutEnvelope', {
      ...options,
      path: { envelopeId },
      body: { status: 'sent' },
    });
  }
  voidEnvelope(envelopeId, reason, options = {}) {
    if (typeof reason !== 'string' || !reason.trim() || [...reason].length > 200)
      throw invalid('Enter a void reason of 1–200 characters.');
    return this.invoke('Envelopes_PutEnvelope', {
      ...options,
      path: { envelopeId },
      body: { status: 'voided', voidedReason: reason.trim() },
    });
  }
  resendEnvelope(envelopeId, options = {}) {
    return this.invoke('Envelopes_PutEnvelope', {
      ...options,
      path: { envelopeId },
      query: { resend_envelope: true },
      body: {},
    });
  }
  listRecipients(envelopeId, options = {}) {
    return this.invoke('Recipients_GetRecipients', { ...options, path: { envelopeId } });
  }
  updateRecipients(envelopeId, recipients, options = {}) {
    return this.invoke('Recipients_PutRecipients', {
      ...options,
      path: { envelopeId },
      body: recipients,
    });
  }
  listRecipientTabs(envelopeId, recipientId, options = {}) {
    return this.invoke('Recipients_GetRecipientTabs', {
      ...options,
      path: { envelopeId, recipientId },
    });
  }
  createRecipientTabs(envelopeId, recipientId, tabs, options = {}) {
    return this.invoke('Recipients_PostRecipientTabs', {
      ...options,
      path: { envelopeId, recipientId },
      body: tabs,
    });
  }
  updateRecipientTabs(envelopeId, recipientId, tabs, options = {}) {
    return this.invoke('Recipients_PutRecipientTabs', {
      ...options,
      path: { envelopeId, recipientId },
      body: tabs,
    });
  }
  deleteRecipientTabs(envelopeId, recipientId, tabs, options = {}) {
    return this.invoke('Recipients_DeleteRecipientTabs', {
      ...options,
      path: { envelopeId, recipientId },
      body: tabs,
    });
  }
  async createSenderView(envelopeId, { returnUrl = this.baseURI, ...options } = {}) {
    this.#validateReturnUrl(returnUrl);
    return this.#view('Views_PostEnvelopeSenderView', {
      ...options,
      path: { envelopeId },
      body: { returnUrl },
    });
  }
  async createCorrectView(envelopeId, { returnUrl = this.baseURI, ...options } = {}) {
    this.#validateReturnUrl(returnUrl);
    return this.#view('Views_PostEnvelopeCorrectView', {
      ...options,
      path: { envelopeId },
      body: { returnUrl },
    });
  }
  async createRecipientView(
    envelopeId,
    {
      returnUrl = this.baseURI,
      name,
      email,
      clientUserId,
      authenticationMethod = 'none',
      ...options
    } = {},
  ) {
    this.#validateReturnUrl(returnUrl);
    if (!name?.trim() || !emailValid(email) || !String(clientUserId || '').trim())
      throw invalid(
        'Embedded signing requires the exact recipient name, email, and authenticated app user ID.',
      );
    return this.#view('Views_PostEnvelopeRecipientView', {
      ...options,
      path: { envelopeId },
      body: {
        returnUrl,
        userName: name,
        email,
        clientUserId: String(clientUserId),
        authenticationMethod,
      },
    });
  }
  async #view(operationId, options) {
    const data = await this.invoke(operationId, options);
    let url;
    try {
      url = new URL(data.url);
    } catch {
      throw new DocuSignError('invalid_response', 'DocuSign returned no signing view URL.');
    }
    if (
      url.protocol !== 'https:' ||
      url.username ||
      url.password ||
      !/(^|\.)docusign\.(net|com)$/.test(url.hostname)
    )
      throw new DocuSignError(
        'invalid_response',
        'DocuSign returned an unexpected signing view origin.',
      );
    return { ...data, url: url.href };
  }
  #validateReturnUrl(value) {
    let url;
    try {
      url = new URL(value);
    } catch {
      throw invalid('A valid signing return URL is required.');
    }
    if (url.origin !== new URL(this.baseURI).origin || url.username || url.password)
      throw invalid('The signing return URL must use this application’s origin.');
  }
  listTemplates({ searchText, count = 50, startPosition, signal } = {}) {
    return this.invoke('Templates_GetTemplates', {
      query: { search_text: searchText, count, start_position: startPosition },
      signal,
    });
  }
  instantiateTemplate(
    { templateId, roles, subject = 'Please review and sign', message = '' },
    options = {},
  ) {
    if (
      !templateId ||
      !Array.isArray(roles) ||
      !roles.length ||
      roles.some((role) => !role.roleName || !role.name || !emailValid(role.email))
    )
      throw invalid('Select a template and provide a name and email for each signing role.');
    return this.createDraft(
      {
        templateId,
        templateRoles: roles,
        emailSubject: subject,
        emailBlurb: message,
        status: 'created',
      },
      options,
    );
  }
  listDocuments(envelopeId, options = {}) {
    return this.invoke('Documents_GetDocuments', { ...options, path: { envelopeId } });
  }
  downloadDocument(envelopeId, documentId = 'combined', options = {}) {
    return this.invoke('Documents_GetDocument', {
      ...options,
      path: { envelopeId, documentId },
      responseType: 'bytes',
    });
  }
  auditEvents(envelopeId, options = {}) {
    return this.invoke('AuditEvents_GetAuditEvents', { ...options, path: { envelopeId } });
  }
  formData(envelopeId, options = {}) {
    return this.invoke('FormData_GetFormData', { ...options, path: { envelopeId } });
  }
  updateNotification(envelopeId, notification, options = {}) {
    return this.invoke('Notification_PutEnvelopesEnvelopeIdNotification', {
      ...options,
      path: { envelopeId },
      body: notification,
    });
  }
}
