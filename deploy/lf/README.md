# Deploying listen-fire to a scale-from-zero platform

The image (`deploy/lf/Dockerfile`, built from the repository root) holds one binary, `listen-fire`, plus the built-in Dealroom and web modules, and the cloud slot modules: `s3-files` (the files slot, a bucket on S3, GCS, R2 or MinIO), `models` (the models slot on Gemini, OpenAI or Claude on Vertex, and the ocr slot on Gemini) `document-ai` (the ocr slot on Google Document AI) and `wake-cloud-tasks` (the wake slot on Google Cloud Tasks). Nothing is installed from npm.

The image is node-based and large (about 2.3 GB): the built-in modules are TypeScript and run under node (`serve-module` and tsx) from the pnpm workspace, whose install brings its dev tooling too. That is accepted, since size only costs pull time on a cold start.

Two commands make the whole deployment:

- **`listen-fire serve --port $PORT`** is the doors: webhooks at `/hooks/<external>/<install>` and OAuth callbacks. It also drains due work while it is up. A delivery's runs go on when the sender hangs up, and at most 64 deliveries run at once: one more is queued, as under `--doors-only`, and the drain runs it. Run it as a container behind HTTPS. On compute billed by the request (frozen once a response is sent), add `--doors-only` (or set `LF_DOORS_ONLY=1`): it then drains nothing, and `/hooks/…` queues its events (202, the rows listed) instead of running them in the request.
- **`listen-fire drain --until-idle --max-seconds N`** is a worker. It claims due work rows, runs them, and exits when none is due or after N seconds. Run it as a job.

The container keeps no state. Everything lives in Postgres, so any container can be stopped or replaced at any time, and any number of workers can drain at once (each row is claimed by one worker, each run stepped by whoever holds its lease).

## Configuration

- The store: the default project's `lf.yaml` names the Postgres store module (`core: { store: "@builtin/postgres" }`). Its settings come from the environment: `LF_SECRET__STORE_POSTGRES__EXTERNAL=store=@builtin/postgres` and `LF_SECRET__STORE_POSTGRES__URL`, the Postgres URL ending `?sslmode=verify-full` (TLS, certificate and host name checked). Set the URL as a platform secret.
- The store's schema: run `listen-fire connect store=@builtin/postgres` once (and again after an upgrade) with the same environment. It creates and migrates the store's own `lf` schema and exits.
- The files slot (off by default): the image carries the ready install entry `s3_files` under `/srv/lf/project/externals/`. Name it in `lf.yaml` (`core: { files: s3_files }`) and set its settings from the environment, as for the store: `LF_SECRET__S3_FILES__EXTERNAL=s3_files` with `__BUCKET`, `__REGION` and, as the service needs, `__ENDPOINT`, `__PATH_STYLE`, `__ACCESS_KEY_ID`, `__SECRET_ACCESS_KEY`. If you mount your own project over `/srv/lf/project`, copy that folder from the image's `externals/`. It starts by `command` under tsx, since a core module is not served with `module:`.
- The limiter slot (off by default; one shared count across workers): the image build runs `listen-fire add limiter=@lf/postgres` in the default project. That step needs network access at build time, and the module on the modules list (`https://raw.githubusercontent.com/listen-fire/modules/main/list`, or the list `LF_MODULES_LIST` names) with a released version. Name it in `lf.yaml` (`core: { limiter: "@lf/postgres" }`) and set its settings from the environment, as for the store: `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres` and `LF_SECRET__LIMITER_POSTGRES__URL` (the Postgres URL, ending `?sslmode=verify-full`; a URL with no `sslmode` is read the same way, and a database without TLS needs `?sslmode=disable` written out), and `__SCHEMA` if the schema is not `lf_postgres_limiter`. The entry names its module with `__MODULE` where the store's says `__EXTERNAL`: listen-fire reads both alike, and `__MODULE` is what `listen-fire connect` writes for an installed module. Then run `listen-fire connect limiter=@lf/postgres` once with the same environment: it creates the module's two tables and exits. If you mount your own project over `/srv/lf/project`, run `listen-fire add limiter=@lf/postgres` in it, since the image's `lf.lock` and `lf-modules/` are replaced. A database whose certificate your own authority signed needs `LF_SECRET__LIMITER_POSTGRES__LF_TLS_ROOTS`, the path of a PEM file in the container. The module connects only to the host and port in the URL.
- Models, and OCR (all off by default): the image carries the install entries `models`, `models_ocr` and `document_ai`. Name them in `lf.yaml` (`core: { models: models, ocr: document_ai }`, or `ocr: models_ocr` for Gemini reading the file itself) and set their settings from the environment: `LF_SECRET__MODELS__EXTERNAL=models` with `__VENDOR` and its credentials; `LF_SECRET__DOCUMENT_AI__EXTERNAL=document_ai` with `__PROJECT`, `__LOCATION`, `__PROCESSOR_ID` and, for long files, `__BUCKET`. On Google Cloud leave the service account settings unset to use the service's own identity. The commented `lf.yaml` in the image lists them.
- The wake slot (off by default): the image carries the install entry `wake_cloud_tasks`, which turns each row's due time into a Google Cloud Tasks task that starts the drain job ([its README](../../modules/wake-cloud-tasks/README.md)). Name it in `lf.yaml` (`core: { wake: wake_cloud_tasks }`) and set its settings from the environment on the serve and the job alike: `LF_SECRET__WAKE_CLOUD_TASKS__EXTERNAL=wake_cloud_tasks` with `__QUEUE`, `__JOB`, `__INVOKER_SERVICE_ACCOUNT` and, optionally, `__COALESCE_WINDOW_MS`. On Google Cloud leave the key pair (`__CLIENT_EMAIL`, `__PRIVATE_KEY`) unset to use the service's own identity.
- The secrets slot (off by default: the image reads credentials from `LF_SECRET__…` and an optional secrets file). Workers that share one vault of credentials, so a token one refreshes is kept for all and two workers refresh it once, fill the slot with a secrets module (the wire: [secrets-slot.md](../../docs/contracts/secrets-slot.md)). Give it an install entry under `/srv/lf/project/externals/`, name it in `lf.yaml` (`core: { secrets: acme_vault }`), and feed its own settings through the environment, not through itself: `LF_SECRET__ACME_VAULT__EXTERNAL=acme_vault` with `LF_SECRET__ACME_VAULT__<SETTING>` for each setting it declares. A project naming a secrets module whose settings are in neither the environment nor the secrets file is refused as it loads. The credentials then live in the module; `LF_SECRET__<CREDENTIAL>__<FIELD>` still lies over what it holds. A module that keeps them read-only (the deployment fills them) answers `listen-fire credential` and `listen-fire connect` with a refusal naming the module; a refreshed token is still written back.
- The movements slot (off by default: the image reads the movements folder of its project). A deployment that keeps each tenant's movements in a store of its own fills the slot with a movements module (the wire: [movements-slot.md](../../docs/contracts/movements-slot.md)). Give it an install entry under `/srv/lf/project/externals/` declaring a `tenant` setting, name it in `lf.yaml` (`core: { movements: acme_movements }`), and feed its settings through the environment, per process: `LF_SECRET__ACME_MOVEMENTS__EXTERNAL=acme_movements` with `LF_SECRET__ACME_MOVEMENTS__TENANT=<team id>`. listen-fire sends them on every request and never reads the tenant itself. The module's settings never come from the secrets slot; a project naming a movements module whose settings are in neither the environment nor the secrets file is refused as it loads. `lf.yaml` and the externals folder stay in the image or the mounted project. A module that keeps the movements read-only makes `listen-fire upgrade` and `listen-fire init` refuse with a message naming it.
- Runs and credentials on the hosted platform: a cloud `listen-fire` can keep its runs there through the store slot and its credentials through the secrets slot (`core: { store: …, secrets: … }`, each naming a module that talks to the platform). The platform's SELF_HOSTING guide, in the `lf-platform` repository, documents the routes those modules call.
- `PORT`: the port `serve` listens on (default 8080). `LF_BIND` defaults to `0.0.0.0` in the image (the binary's own default is loopback).
- `LF_MOVEMENTS_REFRESH_MS`: the pause `serve` and `drain` take after a movements module that answers its watch at once with no events (default 5000; at least 100 ms). A module that holds its watch is followed as it changes, not on this timer.
- Credentials for third parties: `LF_SECRET__<CREDENTIAL>__<FIELD>` environment variables.
- `publicUrl` in `lf.yaml`: the HTTPS address the platform gives the serve container, needed for OAuth redirects.
- Your movements: mount or bake your own project folder over `/srv/lf/project` (its `lf.yaml`, `movements/`, `externals/`). The default project has no movements.

## The secrets module

See the secrets bullet under Configuration: the module is named in `lf.yaml`, and its settings come from `LF_SECRET__<MODULE>__<SETTING>`. Check a module of your own against the contract with `listen-fire --contract-secrets-slot --dir <project>` and the cases in `secrets_slot_contract.test.ts`.

## The movements module

See the movements bullet under Configuration: the module is named in `lf.yaml`, and its settings, the tenant among them, come from `LF_SECRET__<MODULE>__<SETTING>`. Check a module of your own against the contract with `listen-fire --contract-movements-slot --dir <project>` and the cases in `movements_slot_contract.test.ts`.

## The platform shape

1. Deploy the image as a service running its default command, with minimum instances at least 1 (or 0 if the platform wakes a container on the first request and senders retry webhooks), HTTPS in front, and the store's environment set.
2. Deploy the same image as a job whose command is `listen-fire drain --until-idle --max-seconds 55`, with the same environment. Trigger it:
   - on a schedule (every minute) for timers and awaits to wake, or
   - by queue depth, where the platform can scale jobs on a Postgres query: start one worker per few due rows.
3. A worker that finds nothing due exits at once, so a frequent schedule costs little.
4. To start a worker as soon as work is due rather than on the next tick, fill the [wake slot](../../docs/core-slots.md#the-wake) with `wake_cloud_tasks` (see Configuration). listen-fire tells it "ready now" when the doors queue an event and "ready at T" when a run parks on a timer, and each becomes a Cloud Tasks task that starts the job. Reduce the schedule to an hourly safety net: it finds work whose wake failed.

Set `--max-seconds` below the platform's job time limit: it stops claiming new rows after N seconds, and a run in progress finishes its step first.

## Local trial

```bash
docker compose -f deploy/lf/docker-compose.yml up --build
```

Starts Postgres, runs the store's setup, then one `serve` on port 8080 and a drain loop.
