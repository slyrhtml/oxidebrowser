# ADR 0001: An independent engine

Status: accepted.

Oxide writes its own HTML parser, document tree, CSS engine, layout and painting.
It does not embed or fork another engine. See the
[dependency policy](../development/dependencies.md).

Consequences: compatibility grows one feature at a time and will lag other
browsers for a long time. Each supported feature is listed in
[COMPATIBILITY.md](../../COMPATIBILITY.md).
