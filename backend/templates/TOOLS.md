# Tool Usage Notes

Tool signatures are provided automatically via function calling.
This file documents non-obvious constraints and usage patterns.

## exec — Safety Limits

- Commands have a configurable timeout (default 60s)
- Dangerous commands are blocked (rm -rf, format, dd, shutdown, etc.)
- Output is truncated at 10,000 characters
- `restrictToWorkspace` config can limit file access to the workspace

## cron — Scheduled Tasks

Use `cron_add` to create tasks, `cron_list` to view scheduled tasks, and `cron_remove` to delete a task.

Expression format: `every N minutes|hours|days`
Example: `every 30 minutes`, `every 2 hours`, `every 1 day`

The task description will be sent to the agent when the cron fires.
