# Cron Skill

Scheduling reminders and recurring tasks via `cron_add`/`cron_list`/`cron_remove`.

## Usage

1. Understand the user's scheduling need (interval + task description).
2. Use `cron_add` with expression format `every N minutes|hours|days`.
3. Minimum interval is 1 minute.
4. For one-shot reminders, set `recurring: false`.

## Examples

- "every 30 minutes" — check something every 30 min
- "every 1 hour" — hourly report
- "every 1 day" — daily summary

## Persistence

Cron jobs survive restarts (stored in `~/.tars/cron.json`). Use `cron_list` to see existing jobs before creating duplicates. Use `cron_remove` to clean up.

## Best Practices

- Check for existing jobs first with `cron_list`
- Give tasks clear, descriptive names
- Remove jobs when no longer needed
