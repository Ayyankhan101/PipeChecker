# Workflow timing pilot

Run `pipechecker timing --history runs-v1.json` to look for sustained slowdowns in completed GitHub Actions runs. The command reads one local history file for one repository and works offline. Use `--format json` for a machine-readable report. Exit code `0` means the report ran successfully. Invalid or unreadable history returns `2`.

You can also run `timing --history runs-v1.json` in the terminal inside `pipechecker gui`. Keep the history file inside the selected folder.

## History file

Use one record per completed attempt. Record completion time as Unix seconds in UTC and elapsed duration in seconds. The workflow path is relative to the repository root and uses `/` separators. Use the original run ID and event name. For `status`, provide the run conclusion, such as `success`, `failure`, or `cancelled`.

```json
{
  "version": 1,
  "runs": [
    {
      "workflow_path": ".github/workflows/build.yml",
      "event": "push",
      "run_id": 10001,
      "completed_at_unix_seconds": 1770000000,
      "attempt": 1,
      "status": "success",
      "duration_seconds": 150
    }
  ]
}
```

The report groups runs by workflow path and event and orders them by completion time, using the run ID to break ties. Identical copies of an attempt count once. Conflicting copies are an input error. It takes at least 25 successful first attempts of 30 seconds or longer in the same group to produce a decision. The report includes coverage and explains when a group has insufficient history. Supply continuous history across invocations so that each report can replay the cooldown consistently.

From your GitHub repository checkout, you can export the latest 100 completed runs for a workflow with `gh` and `jq`. Replace `build.yml` and its path with your workflow. The export uses the last update time as an approximation for completion. [GitHub workflow runs API](https://docs.github.com/en/rest/actions/workflow-runs#list-workflow-runs-for-a-workflow)

```sh
gh api -X GET 'repos/{owner}/{repo}/actions/workflows/build.yml/runs' \
  -f status=completed -f per_page=100 |
  jq --arg path '.github/workflows/build.yml' '{version: 1, runs: [
    .workflow_runs[] | select(.run_started_at and .updated_at and .conclusion) |
    (.updated_at | fromdateiso8601) as $completed |
    {workflow_path: $path, event, run_id: .id, completed_at_unix_seconds: $completed,
     attempt: .run_attempt, status: .conclusion,
     duration_seconds: ($completed - (.run_started_at | fromdateiso8601))} |
    select(.duration_seconds >= 0)
  ]}' > runs-v1.json
```

## What an alert means

The detector compares the median of the most recent five comparable runs with the median of the 20 comparable runs immediately before them. It alerts at an increase of at least 20% and 30 seconds, then suppresses repeat alerts for the next five comparable runs. The JSON report provides the latest state and the timestamp of the most recent alert still represented in the supplied history. The elapsed durations can include waits and reflect changes such as runner load or workflow configuration. Use an alert as a starting point for investigation.

For a synthetic slowdown, create 20 runs at 150 seconds and five at 180 seconds, then run the command. The example uses `jq`.

```sh
jq -n '{version: 1, runs: [range(1; 26) as $id | {
  workflow_path: ".github/workflows/build.yml", event: "push", run_id: $id,
  completed_at_unix_seconds: (1770000000 + $id * 300), attempt: 1,
  status: "success", duration_seconds: (if $id <= 20 then 150 else 180 end)
}]}' > runs-v1.json
pipechecker timing --history runs-v1.json --format json
```

The timing report is a separate command from the `--run-history` audit option used by PC025. Use the timing schema above for `pipechecker timing` and the [PC025 history format](../README.md) for timeout audits.
