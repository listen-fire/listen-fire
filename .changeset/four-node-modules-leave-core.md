---
"@listen-fire/engine": minor
---

The Cloud Tasks wake module, the models module (Claude on Vertex, Gemini on Google Cloud, and its Gemini ocr install), the Document AI ocr module and the S3 files module no longer come with listen-fire. Each is an npm package (`@listen-fire/wake-cloud-tasks`, `@listen-fire/models`, `@listen-fire/document-ai`, `@listen-fire/s3-files`) published from a repository of its own, and each README says how to install it.

The way listen-fire starts a module from an `externals/<name>/lf-external.yaml` entry is unchanged, and so is everything about how a project names and connects these four.

### Breaking

- The four are no longer in the release archive, the Docker image or this repository. The image's `externals/` folder no longer has the entries `s3_files`, `models`, `models_ocr`, `document_ai` and `wake_cloud_tasks`, and `listen-fire connect` no longer lists them from the archive.
- If you build on the Docker image, or install from the release archive, and name one of the four in `lf.yaml`, the module will not start until you add it yourself: install the npm package into `externals/<name>/`, copy the package's `lf-external.yaml` to `externals/<name>/lf-external.yaml`, and keep the name in `core:` as before. `deploy/lf/README.md` shows the steps.
