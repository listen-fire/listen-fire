# @lf/models-gemini

## 0.1.0

- The models role filled by Google's Gemini API with an API key: `models=@lf/gemini`. First released with listen-fire 0.18.0, as an installed module. It answers `models.call` and `models.prices`, with usage and cost on every answer.
- Settings: `api_key` (secret) and `model`. Reaches `generativelanguage.googleapis.com`, or the connection's base URL override. Gemini on Google Cloud (a service account) is not in this release.
- A reply cut off at `maxTokens` is continued where it stopped. A call with a `schema` is asked for as one forced function call.
- A failed request is retried by the attempts and delays of the shared behaviour file. A failure's text holds no run of 6 or more characters of the key.
