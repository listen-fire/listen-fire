# @lf/ocr-gemini

## 0.1.0

- The ocr role filled by Google's Gemini API with an API key: `ocr=@lf/gemini`. It answers `ocr.read` and `ocr.prices`, reads a PDF or an image through one `generateContent` request with the file inline, and charges the run by the tokens the reply reports.
- Settings: `api_key`, `model`, `model_map`, and the overrides `max_output_tokens`, `max_file_bytes`, `request_timeout_ms`, `tokens_per_page`.
- Reaches `generativelanguage.googleapis.com`, or the connection's base URL override.
- A read Gemini billed and that then failed (the output ceiling, a SAFETY or RECITATION stop, a refused file) carries the cost of every attempt whose answer gave token counts in its refusal's `data.cost`, and the host charges it.
