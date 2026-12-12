# Performance

No benchmarks have been run. Nothing here is a claim of speed, and nothing has
been compared with another browser.

## Single observations

Release build, Apple M4 Pro, macOS 26.5, 2026-12-12. One run each, so treat
them as rough sanity checks.

| What | Observed |
|---|---|
| Window setup to first frame presented | 217 ms |
| CPU time used between 4 s and 14 s after launch, one local page open | none measurable |
| Resident memory, one local page open (before layout had its own copy of the fonts; not measured since) | about 100 MB |
| Style, layout and paint of a long Wikipedia article | 127 ms |
| Same article on the layout thread, first time, including reading the fonts | 143 ms |
| Its relayout when images arrived, reusing styles | 22 ms |

## Requirements

- The UI thread never blocks on network or disk.
- Idle windows do not redraw: the event loop waits for events.
- Queues are bounded and responses have size limits.

## To measure

Cold and warm start, time to first frame, navigation latency, style, layout and
paint time, idle CPU, memory at idle and per tab, scroll frame times and input
latency.

Results will be recorded here with the machine, OS, build profile and method.
