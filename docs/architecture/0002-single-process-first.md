# ADR 0002: One process first

Status: accepted.

The first milestones run in a single process. Crate boundaries follow the future
process boundaries (network, content, GPU, browser) so they can be split behind
typed IPC later.

Consequence: there is no sandbox yet. A crash or memory-safety bug in page
handling affects the whole browser. Oxide must not be used for sensitive
browsing until process isolation exists and has been reviewed.
