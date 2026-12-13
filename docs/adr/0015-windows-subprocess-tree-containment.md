# 0015: windows subprocess tree containment

## Context

`platform::process::OwnedChild` must kill a whole subprocess tree: yt-dlp spawns a
javascript runtime that can outlive it. the tree is contained by a job object. stable
rust cannot create the child inside the job — `ProcThreadAttributeList` /
`spawn_with_attributes` (and `CommandExt::job_list`) are nightly-only — so the child is
spawned first and assigned afterwards.

## Decision

- spawn with std, then `AssignProcessToJobObject`. a failed assignment kills the child
  and reports the error instead of letting it run uncontained.
- accept the window between spawn and assignment: a descendant created in that window
  is outside the job, so `TerminateJobObject` misses it.
- revisit when stable rust exposes a start-time job list. the replacement is
  `spawn_with_attributes` with `PROC_THREAD_ATTRIBUTE_JOB_LIST`, or a direct
  `CreateProcessW` with a `STARTUPINFOEX`.

## Consequences

- containment is best-effort rather than atomic; `capture` also terminates the child
  after it exits so descendants holding pipe handles cannot stall the reader threads.
- unix uses a process group for the same purpose, which the kernel makes atomic.
