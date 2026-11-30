# Source line limit

Run the checker from the repository root:

```powershell
cargo run --manifest-path tools\line-limit\Cargo.toml
```

The default checks both staged content and the working tree. Use `-- --staged`
to check only the exact Git index, including staged additions.

The limit is 600 nonblank lines per checked source file, including comments.
Generated directories, vendored code, package output, lockfiles, and
documentation/assets are excluded. Unknown file types are checked
conservatively, and unreadable or non-UTF-8 source files fail the check.

There are no exceptions. Add an exact-path exception only with explicit user
approval, a finite higher limit, and a reason in `src\main.rs`. Stage checker
source and manifest changes before committing so the hook runs the staged
checker.
