---
"@listen-fire/slack": minor
"@listen-fire/affinity": patch
---
`SLACK_MESSAGE` is retired: it wrote a message's text with a model, and no host lent the Slack module one, so every call failed. Write the message text in the program, or extract it first with a declared node. A program that still calls it is refused by `listen-fire check`, which names the function (`MOV_FUNCTION_UNKNOWN`). The message's text field offers no function now.

### Breaking

- `SlackHosted`, `slackModuleWith`, `SlackSources.compose`, `composeSlackMessage`, `SlackComposeChat`, `SLACK_COMPOSE_MODEL` and `SLACK_MESSAGE_FUNCTION` are gone, with `compose.ts`. Use `slackModule`, or `defineSlackModule()`, which takes nothing.
- `SlackAdapter.invokeFieldFunction` answers every name as an unknown function.

The package descriptions of Slack and Affinity say they run as a WebAssembly component.
