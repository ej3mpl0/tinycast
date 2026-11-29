// Adapted from Tinycast (macOS) Scripts/raycast-runtime/src/api/oauth.js, AGPL-3.0.
// Raycast's OAuth PKCE client (RFC 7636). The request is built for real so `@raycast/utils`'
// OAuthService loads and runs up to sign-in; the browser step needs a host flow Windows lacks yet.

import { createHash, randomBytes } from "node:crypto";
import { JsonFileStore } from "../storage.js";
import { nestedEnums } from "./enums.generated.js";
import { dataFile, unsupported } from "./system.js";

const RedirectMethod = nestedEnums.OAuth.RedirectMethod;
const clientIdMetadataDocument = "https://www.raycast.com/.well-known/oauth-client-metadata/raycast.json";

const redirects = {
  [RedirectMethod.Web]: "https://raycast.com/redirect?packageName=Extension",
  [RedirectMethod.App]: "raycast://oauth?package_name=Extension",
  [RedirectMethod.AppURI]: "com.raycast:/oauth?package_name=Extension",
  [RedirectMethod.ClientIdMetadataDocument]: "com.raycast:/oauth",
};

const expiryMarginSeconds = 10;

const randomURLSafe = (size) => randomBytes(size).toString("base64url");

let tokenStore = null;
function tokens() {
  tokenStore ??= new JsonFileStore(dataFile("oauth-tokens.json"));
  return tokenStore;
}

class PKCEClient {
  constructor(options) {
    if (!redirects[options.redirectMethod]) throw new Error(`Unknown redirect method: ${options.redirectMethod}`);
    this.redirectMethod = options.redirectMethod;
    this.providerName = options.providerName;
    this.providerIcon = options.providerIcon;
    this.providerId = options.providerId ?? options.providerName;
    this.description = options.description;
  }

  async authorizationRequest({ endpoint, clientId, scope, extraParameters }) {
    const codeVerifier = randomURLSafe(32);
    const request = {
      clientId: clientId ?? (this.redirectMethod === RedirectMethod.ClientIdMetadataDocument ? clientIdMetadataDocument : undefined),
      codeVerifier,
      codeChallenge: createHash("sha256").update(codeVerifier).digest("base64url"),
      state: randomURLSafe(16),
      redirectURI: redirects[this.redirectMethod],
    };
    const query = {
      response_type: "code",
      client_id: request.clientId,
      redirect_uri: request.redirectURI,
      scope,
      state: request.state,
      code_challenge: request.codeChallenge,
      code_challenge_method: "S256",
      ...extraParameters,
    };
    return {
      ...request,
      toURL() {
        const url = new URL(endpoint);
        for (const [key, value] of Object.entries(query)) {
          if (value !== undefined) url.searchParams.set(key, value);
        }
        return url.toString();
      },
    };
  }

  authorize() {
    return unsupported(`Signing in to ${this.providerName} (OAuth)`);
  }

  async setTokens(options) {
    const scope = options.scope;
    await tokens().set(this.providerId, {
      accessToken: options.accessToken ?? options.access_token,
      refreshToken: options.refreshToken ?? options.refresh_token,
      idToken: options.idToken ?? options.id_token,
      expiresIn: options.expiresIn ?? options.expires_in,
      scope: Array.isArray(scope) ? scope.join(" ") : scope,
      updatedAt: new Date().toISOString(),
    });
  }

  async getTokens() {
    const stored = tokens().read()[this.providerId];
    return stored ? tokenSet(stored) : undefined;
  }

  async removeTokens() {
    await tokens().delete(this.providerId);
  }
}

function tokenSet(stored) {
  const updatedAt = new Date(stored.updatedAt);
  return {
    ...stored,
    updatedAt,
    isExpired() {
      if (!Number.isFinite(stored.expiresIn)) return false;
      return Date.now() >= updatedAt.getTime() + (stored.expiresIn - expiryMarginSeconds) * 1000;
    },
  };
}

export const OAuth = { PKCEClient, RedirectMethod, clientIdMetadataDocument };
