# ADR 0007: How an `async` function waits

Status: accepted.

The interpreter walks the syntax tree on the Rust stack
([ADR 0005](0005-oxide-script.md)). An `async` function has to stop halfway, let
other code run, and carry on, and a stack cannot be set aside in safe Rust.

The walk for `async` function bodies is written a second time as Rust futures
(`eval/suspending.rs`), so the compiler keeps what is under way on the heap.

- Only statements and expressions with an `await` inside are run this way. The
  rest of the body is handed to the ordinary walk, and both do their work
  through the same methods, so that they cannot differ in what an operation
  does. They can differ in the order of operations, which tests have to cover.
- The realm is not shared with a waiting function. It is swapped into the
  function's future while that runs and swapped out when it stops, so there is
  no shared mutable state and no lock that is ever waited on.
- A waiting function is owned by the promise it waits for. Dropping the realm
  drops it.

Two other ways were turned down. A thread for each waiting function would keep
one copy of the walk, but pages wait on hundreds of things at once, and a chain
of `async` calls would make a chain of threads. A bytecode compiler with its own
stack would do away with both walks and is the likely end, but it is a rewrite
of the interpreter, to be taken on measurements. Generators can be built the
same way as `await` until then.

The price is a second walk to keep in step, and more stack for each nested
`async` call: a debug build allows about 900, against about 2,500 ordinary
calls.
