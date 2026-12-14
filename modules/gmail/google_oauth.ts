// How a Google sign in is made: Google's OAuth endpoints and the offline
// consent parameters that make it issue a refresh token. Data only. Gmail keeps
// its own copy: a module imports no other module.

/** Google's OAuth endpoints. */
export const GOOGLE_OAUTH2_ENDPOINTS = {
  authorizeUrl: 'https://accounts.google.com/o/oauth2/v2/auth',
  tokenUrl: 'https://oauth2.googleapis.com/token',
} as const;

/** `access_type=offline` with `prompt=consent` is what makes Google issue a
 *  refresh token on every connect, not only on an account's first grant. */
export const GOOGLE_OFFLINE_CONSENT = { access_type: 'offline', prompt: 'consent' } as const;
