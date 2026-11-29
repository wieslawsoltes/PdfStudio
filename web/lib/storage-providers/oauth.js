import { StorageError, cancelled, checkSignal } from './contracts.js';

const base64url = (bytes) =>
  btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '');
export async function createPkce(cryptoImpl = globalThis.crypto) {
  const verifier = base64url(cryptoImpl.getRandomValues(new Uint8Array(48)));
  return {
    verifier,
    challenge: base64url(
      new Uint8Array(await cryptoImpl.subtle.digest('SHA-256', new TextEncoder().encode(verifier))),
    ),
  };
}
export function oauthEndpoints(provider, tenant = 'common') {
  if (provider === 'dropbox')
    return {
      authorize: 'https://www.dropbox.com/oauth2/authorize',
      token: 'https://api.dropboxapi.com/oauth2/token',
      scope: 'files.metadata.read files.metadata.write files.content.read files.content.write',
    };
  if (provider === 'onedrive') {
    if (!/^(common|consumers|organizations|[a-zA-Z0-9][a-zA-Z0-9.-]{0,253})$/.test(tenant))
      throw new StorageError('invalid', 'Invalid Microsoft tenant.');
    const base = `https://login.microsoftonline.com/${encodeURIComponent(tenant)}/oauth2/v2.0`;
    return {
      authorize: `${base}/authorize`,
      token: `${base}/token`,
      scope: 'https://graph.microsoft.com/Files.ReadWrite',
    };
  }
  throw new StorageError('unsupported', 'This provider does not use the PKCE browser flow.');
}
function publicConfig(provider, config, baseURI) {
  if (typeof config?.clientId !== 'string' || !config.clientId.trim())
    throw new StorageError(
      'not_configured',
      'Register an OAuth application and enter its public client ID first.',
    );
  const redirect = new URL(config.redirectUri || 'oauth-callback.html', baseURI);
  const origin = new URL(baseURI).origin;
  if (
    redirect.origin !== origin ||
    redirect.hash ||
    redirect.search ||
    (!['https:'].includes(redirect.protocol) &&
      !['localhost', '127.0.0.1'].includes(redirect.hostname))
  )
    throw new StorageError(
      'invalid',
      'The OAuth callback must use this application’s origin, HTTPS, and no query or fragment.',
    );
  return { ...config, clientId: config.clientId.trim(), redirectUri: redirect.href, provider };
}
/** Access tokens and outstanding PKCE verifiers remain in this instance's private memory. */
export class OAuthBroker {
  #sessions = new Map();
  #pending = new Map();
  #expiry = new Map();
  #grants = new Set();
  #errors = new Map();
  constructor({
    windowImpl = globalThis.window,
    documentImpl = globalThis.document,
    fetchImpl = globalThis.fetch,
    cryptoImpl = globalThis.crypto,
    now = () => Date.now(),
    onChange = () => {},
    broadcastChannelImpl = windowImpl?.BroadcastChannel,
    googleLoadTimeoutMs = 20000,
  } = {}) {
    this.window = windowImpl;
    this.document = documentImpl;
    this.fetch = fetchImpl;
    this.crypto = cryptoImpl;
    this.now = now;
    this.onChange = onChange;
    this.BroadcastChannel = broadcastChannelImpl;
    this.googleLoadTimeoutMs = googleLoadTimeoutMs;
    this.googleReady = false;
    this.googleLoading = null;
  }
  status(provider) {
    const state = this.connected(provider)
      ? 'connected'
      : this.#pending.has(provider)
        ? 'connecting'
        : provider === 'google-drive' && this.googleLoading
          ? 'loading'
          : this.#errors.has(provider)
            ? 'error'
            : !this.window?.open || !this.crypto?.subtle
              ? 'unavailable'
              : provider === 'google-drive' && !this.googleReady
                ? 'loading'
                : 'ready';
    return {
      state,
      ready:
        state === 'ready' ||
        state === 'connected' ||
        (state === 'error' && (provider !== 'google-drive' || this.googleReady)),
      error: this.#errors.get(provider) || null,
    };
  }
  token(provider) {
    const session = this.#sessions.get(provider);
    if (!session || session.expiresAt <= this.now() + 30000) {
      this.#sessions.delete(provider);
      throw new StorageError(
        'auth_required',
        'Your storage session expired. Choose Connect again.',
      );
    }
    return session.token;
  }
  connected(provider) {
    const session = this.#sessions.get(provider);
    return !!session && session.expiresAt > this.now() + 30000;
  }
  disconnect(provider) {
    this.#sessions.delete(provider);
    clearTimeout(this.#expiry.get(provider));
    this.#expiry.delete(provider);
    this.#errors.delete(provider);
    this.#pending.get(provider)?.cancel();
    this.onChange();
  }
  #store(provider, data) {
    if (
      typeof data.access_token !== 'string' ||
      !data.access_token ||
      data.token_type?.toLowerCase() !== 'bearer'
    )
      throw new StorageError(
        'auth_failed',
        'The provider returned an invalid authorization response.',
      );
    const seconds = Number(data.expires_in);
    if (!Number.isFinite(seconds) || seconds <= 0)
      throw new StorageError('auth_failed', 'The provider did not return a valid token expiry.');
    this.#sessions.set(provider, {
      token: data.access_token,
      expiresAt: this.now() + seconds * 1000,
    });
    this.#grants.add(provider);
    this.#errors.delete(provider);
    clearTimeout(this.#expiry.get(provider));
    const timer = setTimeout(
      () => {
        this.#sessions.delete(provider);
        this.#expiry.delete(provider);
        this.onChange();
      },
      Math.min(2147483647, Math.max(0, seconds * 1000 - 30000)),
    );
    timer.unref?.();
    this.#expiry.set(provider, timer);
    this.onChange();
  }
  prepareGoogle() {
    if (this.window?.google?.accounts?.oauth2) {
      this.googleReady = true;
      this.#errors.delete('google-drive');
      return Promise.resolve();
    }
    if (this.googleLoading) return this.googleLoading;
    if (!this.document?.createElement)
      return Promise.reject(new StorageError('unsupported', 'Google sign-in requires a browser.'));
    this.#errors.delete('google-drive');
    this.googleLoading = new Promise((resolve, reject) => {
      const script = this.document.createElement('script');
      let finished = false;
      const finish = (error) => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        script.onload = script.onerror = null;
        if (error) {
          this.googleReady = false;
          this.#errors.set('google-drive', error.message);
          script.remove?.();
          reject(error);
        } else resolve();
      };
      const timeout = setTimeout(
        () =>
          finish(
            new StorageError(
              'network',
              'Google sign-in did not load. Check your connection, then choose Retry sign-in.',
            ),
          ),
        this.googleLoadTimeoutMs,
      );
      timeout.unref?.();
      script.src = 'https://accounts.google.com/gsi/client';
      script.async = true;
      script.defer = true;
      script.referrerPolicy = 'no-referrer';
      script.onload = () => {
        this.googleReady = !!this.window?.google?.accounts?.oauth2;
        finish(
          this.googleReady
            ? null
            : new StorageError(
                'auth_failed',
                'Google sign-in could not initialize. Choose Retry sign-in.',
              ),
        );
      };
      script.onerror = () =>
        finish(
          new StorageError(
            'network',
            'Google sign-in could not be loaded. Check your connection and content blocker, then retry.',
          ),
        );
      try {
        this.document.head.append(script);
      } catch {
        finish(
          new StorageError('network', 'Google sign-in could not be loaded. Choose Retry sign-in.'),
        );
      }
    }).finally(() => {
      this.googleLoading = null;
      this.onChange();
    });
    this.onChange();
    return this.googleLoading;
  }
  connect(provider, config, { signal, prompt } = {}) {
    checkSignal(signal);
    if (this.#pending.has(provider))
      throw new StorageError('busy', 'A connection request is already open.');
    this.#errors.delete(provider);
    if (provider === 'google-drive') return this.#google(config, signal, prompt);
    if (prompt != null && !['', 'select_account', 'consent'].includes(prompt))
      throw new StorageError('invalid', 'Unsupported sign-in prompt.');
    if (
      !this.window?.open ||
      !this.document?.baseURI ||
      !this.crypto?.subtle ||
      !this.crypto?.getRandomValues
    )
      throw new StorageError(
        'unsupported',
        'Web sign-in requires a secure browser. Use System Files to access your device’s signed-in storage providers.',
      );
    const validated = publicConfig(provider, config, this.document.baseURI),
      endpoints = oauthEndpoints(provider, validated.tenant || 'common');
    // Keep this before the first digest/await for Safari's transient user activation.
    let popup;
    try {
      popup = this.window.open('about:blank', '_blank', 'popup,width=520,height=720');
    } catch {}
    if (!popup)
      throw new StorageError(
        'popup_blocked',
        'Allow the sign-in popup and retry, or choose System Files to open files through your device’s signed-in storage providers.',
      );
    return new Promise((resolve, reject) => {
      let finished = false,
        verifier = '',
        state = base64url(this.crypto.getRandomValues(new Uint8Array(32))),
        timeout,
        poll,
        channel;
      const exchangeController = new AbortController();
      const expiresAt = this.now() + 5 * 60 * 1000;
      const finish = (error) => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        clearInterval(poll);
        channel?.close();
        exchangeController.abort();
        this.window.removeEventListener('message', receive);
        signal?.removeEventListener('abort', abort);
        this.#pending.delete(provider);
        try {
          popup.close();
        } catch {}
        if (error && error.kind !== 'cancelled') this.#errors.set(provider, error.message);
        this.onChange();
        if (error) reject(error);
        else resolve();
      };
      const abort = () => finish(cancelled());
      const receive = async (event) => {
        if (
          finished ||
          event.origin !== new URL(validated.redirectUri).origin ||
          (!event.fromChannel && event.source !== popup) ||
          event.data?.type !== 'pdf-studio-storage-oauth' ||
          event.data.state !== state ||
          !state
        )
          return;
        // Consume state before token exchange so replayed callback messages do nothing.
        if (this.now() > expiresAt) {
          finish(new StorageError('auth_failed', 'The sign-in request expired. Connect again.'));
          return;
        }
        channel?.postMessage({ type: 'pdf-studio-storage-oauth-accepted', state });
        state = '';
        clearInterval(poll);
        if (event.data.error) {
          finish(new StorageError('auth_denied', 'Storage access was not authorized.'));
          return;
        }
        if (typeof event.data.code !== 'string' || !event.data.code) {
          finish(new StorageError('auth_failed', 'The provider returned no authorization code.'));
          return;
        }
        try {
          const body = new URLSearchParams({
            grant_type: 'authorization_code',
            client_id: validated.clientId,
            redirect_uri: validated.redirectUri,
            code: event.data.code,
            code_verifier: verifier,
          });
          if (provider === 'onedrive') body.set('scope', endpoints.scope);
          const response = await this.fetch(endpoints.token, {
            method: 'POST',
            headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
            body,
            signal: exchangeController.signal,
            credentials: 'omit',
            mode: 'cors',
            redirect: 'error',
          });
          const data = await response.json();
          if (!response.ok)
            throw new StorageError(
              'auth_failed',
              'The provider could not complete sign-in. Check the registered SPA callback and client ID.',
            );
          if (finished) return;
          this.#store(provider, data);
          finish();
        } catch (error) {
          finish(signal?.aborted ? cancelled() : error);
        }
      };
      this.#pending.set(provider, { cancel: abort });
      this.window.addEventListener('message', receive);
      if (typeof this.BroadcastChannel === 'function') {
        try {
          channel = new this.BroadcastChannel(`pdf-studio-storage-oauth:${state}`);
          channel.onmessage = (event) => {
            // BroadcastChannel is same-origin; the unguessable channel/state binds this request.
            if (event.origin && event.origin !== new URL(validated.redirectUri).origin) return;
            void receive({
              ...event,
              data: event.data,
              origin: new URL(validated.redirectUri).origin,
              fromChannel: true,
            });
          };
        } catch {
          channel = null;
        }
      }
      this.onChange();
      signal?.addEventListener('abort', abort, { once: true });
      timeout = setTimeout(
        () =>
          finish(new StorageError('auth_failed', 'The sign-in request timed out. Connect again.')),
        5 * 60 * 1000,
      );
      // COOP can sever WindowProxy and report closed while the sign-in tab is still alive.
      // With the same-origin channel available, explicit Cancel and timeout own cancellation.
      if (!channel)
        poll = setInterval(() => {
          try {
            if (popup.closed) finish(cancelled());
          } catch {}
        }, 400);
      void (async () => {
        try {
          const pkce = await createPkce(this.crypto);
          if (finished) return;
          verifier = pkce.verifier;
          const url = new URL(endpoints.authorize);
          for (const [key, value] of Object.entries({
            client_id: validated.clientId,
            response_type: 'code',
            redirect_uri: validated.redirectUri,
            scope: endpoints.scope,
            state,
            code_challenge: pkce.challenge,
            code_challenge_method: 'S256',
            ...(provider === 'dropbox'
              ? { token_access_type: 'online' }
              : { response_mode: 'query' }),
          }))
            url.searchParams.set(key, value);
          if (provider === 'onedrive' && prompt) url.searchParams.set('prompt', prompt);
          popup.location.href = url.href;
        } catch (error) {
          finish(error);
        }
      })();
    });
  }
  #google(config, signal, prompt) {
    if (typeof config?.clientId !== 'string' || !config.clientId.trim())
      throw new StorageError('not_configured', 'Enter a Google OAuth web client ID first.');
    if (prompt != null && !['', 'consent', 'select_account'].includes(prompt))
      throw new StorageError('invalid', 'Unsupported Google sign-in prompt.');
    if (!this.googleReady) {
      void this.prepareGoogle().catch(() => {});
      throw new StorageError(
        'not_ready',
        'Google sign-in is preparing. Choose Connect again when it is ready.',
      );
    }
    return new Promise((resolve, reject) => {
      let complete = false,
        timeout;
      const finish = (error) => {
        if (complete) return;
        complete = true;
        clearTimeout(timeout);
        signal?.removeEventListener('abort', abort);
        this.#pending.delete('google-drive');
        if (error && error.kind !== 'cancelled') this.#errors.set('google-drive', error.message);
        this.onChange();
        if (error) reject(error);
        else resolve();
      };
      const abort = () => finish(cancelled());
      this.#pending.set('google-drive', { cancel: abort });
      this.onChange();
      signal?.addEventListener('abort', abort, { once: true });
      timeout = setTimeout(
        () =>
          finish(new StorageError('auth_failed', 'The sign-in request timed out. Connect again.')),
        5 * 60 * 1000,
      );
      try {
        const client = this.window.google.accounts.oauth2.initTokenClient({
          client_id: config.clientId.trim(),
          scope: 'https://www.googleapis.com/auth/drive',
          include_granted_scopes: true,
          callback: (data) => {
            if (complete) return;
            try {
              if (data.error)
                throw new StorageError('auth_denied', 'Google Drive access was not authorized.');
              this.#store('google-drive', data);
              finish();
            } catch (error) {
              finish(error);
            }
          },
          error_callback: (error) =>
            finish(
              new StorageError(
                error.type === 'popup_failed_to_open'
                  ? 'popup_blocked'
                  : error.type === 'popup_closed'
                    ? 'cancelled'
                    : 'auth_denied',
                error.type === 'popup_closed'
                  ? 'Storage operation cancelled.'
                  : 'Google sign-in did not finish. Allow its popup and retry, or use System Files for device-managed storage access.',
              ),
            ),
        });
        // SDK readiness is checked before entering this direct user-gesture call.
        client.requestAccessToken({
          prompt: prompt ?? (this.#grants.has('google-drive') ? '' : 'select_account'),
        });
      } catch (error) {
        finish(
          new StorageError('auth_failed', 'Google sign-in could not start. Choose Connect again.', {
            cause: error,
          }),
        );
      }
    });
  }
}
