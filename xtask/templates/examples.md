# Examples

Every Rust example in the kui repository, one page each, with its whole
source. An example has one subject and shows it in every state it has.
Each runs inside the repository's devtools harness (`kui-devtools`,
which is not published): in your own project, take the view and the
`on_event` and launch them with `kui_native::app` as the book does.
The comment at the top of each file says what it shows and how the
repository runs it.

Live examples compile the Rust source shown below them to WebAssembly.
Use Reload example to start a fresh instance. The command-line
tools below write text and have no canvas. The browser hands the
example file names instead of desktop paths, and downloads recordings
as MP4 or WebM. Fragment, line and backdrop blur need WebGPU.
