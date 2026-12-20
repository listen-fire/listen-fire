# @lf/models-anthropic

## 0.1.0

- The models role filled by Anthropic's Messages API: `models=@lf/anthropic`. First released with listen-fire 0.18.0, as an installed module. It answers `models.call` and `models.prices`, with usage and cost on every answer, priced from the table the module is built with.
- Setting: `api_key` (secret). Reaches `api.anthropic.com`, or the connection's base URL override.
- A reply cut off at `maxTokens` is continued where it stopped; a reply that spent its whole ceiling thinking is asked again one effort lower, once.
- A failed request is retried by the attempts and delays of the shared behaviour file. A failure's text holds no run of 6 or more characters of the key.
