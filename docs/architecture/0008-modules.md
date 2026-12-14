# ADR 0008: Where modules come from

Status: accepted.

A module names others by address. Oxide Script has no network or files, and the
rules about what a page may load belong to the program running it.

- The interpreter asks for modules through a trait, `Modules`: one method turns
  a specifier into an address, one gives the source at an address and where it
  turned out to be. The engine implements it over the same fetch as
  `<script src>`, and `oxide --script` over files.
- A module's whole graph is fetched and parsed on the caller's thread before
  any of it is linked or run, so a missing file or a mistake in one runs
  nothing.
- `import()` only notes what was asked and returns a promise. The caller then
  calls `load_imports`, which fetches and runs and settles the promise. No
  loader has to live inside the realm or cross threads, and the caller decides
  when fetching is allowed. The engine allows it while the page loads and not
  afterwards, because what runs then runs on the window's thread and a fetch
  would freeze it.
- An imported name is not a copy. Its binding points at the exporter's, found
  once when the modules are linked.

Turned down: a loader held by the realm and called from inside `import()`. It is
simpler, but it blocks the script on the network and has to outlive the page
load.

To come back to: fetching after the page has loaded needs results delivered to a
running page, which `fetch()` will need too. `await` at the top of a module
needs modules to wait for one another and is not read yet.
