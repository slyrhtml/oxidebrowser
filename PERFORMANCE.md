# Performance

No benchmarks have been run. Nothing here is a claim of speed.

## Requirements

- The UI thread never blocks on network or disk.
- Idle windows do not redraw: the event loop waits for events.
- Queues are bounded and responses have size limits.

## To measure

Cold and warm start, time to first frame, navigation latency, style, layout and
paint time, idle CPU, memory at idle and per tab, scroll frame times and input
latency.

Results will be recorded here with the machine, OS, build profile and method.
