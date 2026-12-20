# @lf/models-openai

## 0.1.0

- The models role filled by OpenAI's Chat Completions API: `models=@lf/openai`. First released with listen-fire 0.18.0, as an installed module. It answers `models.call` and `models.prices`, with usage and cost on every answer.
- Settings: `api_key` (secret) and the settings its README lists. Reaches `api.openai.com`, or the connection's base URL override.
- A reply cut off at `maxTokens` is continued where it stopped. A call with a `schema` is asked for as one forced function call.
- A failed request is retried by the attempts and delays of the shared behaviour file. A failure's text holds no run of 6 or more characters of the key.
