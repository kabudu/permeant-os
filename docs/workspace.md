# Recover unfinished Git work

The Unix CLI built from this branch with `--features ember` can watch
a list of files and restore the task in a **new checkout**. Git supplies
the unchanged base. You choose the files; PermeantOS does not search for
secrets, infer the scope or send the work to an agent.

## Start a watcher

Use trusted local repositories, a private checkpoint directory and a key
stored separately. The following paths are examples. Their parents must
exist. Use a fresh state directory per task.

```sh
permeant-cli workspace keygen /private/keys/my-task
permeant-cli workspace watch \
  --repo /work/project --state /private/checkpoints/my-task \
  --key /private/keys/my-task \
  --task 'Finish the parser and run the parser tests' \
  -- src/parser.rs tests/parser.rs
```

The foreground process prints a JSON receipt after publishing. Wait for
the first one. Use `--once` to take a single stable snapshot. By default
the watcher samples every 500 ms; `--interval-ms` accepts 50–60000.
Two consecutive samples must match. A partially written file that stops
changing **can** be captured. Short-lived or unsaved edits may be missed.
This is not a transactional filesystem snapshot. Stop and start a new task
after changing HEAD. A capture error stops the watcher; monitor its exit.

## Resume

Have a second trusted clone with the same base commit available. Copy the
published state directory privately to the standby if necessary, with mode
0700 and files 0600. Provide the original key by a separate trusted channel.
The watcher does not replicate state or keys across hosts.

```sh
permeant-cli workspace restore \
  --repo /standby/project --state /private/checkpoints/my-task \
  --key /private/keys/my-task --into /work
```

The JSON result contains the new checkout path, task, base commit and
selected paths. Review the diff, including untracked files, and run tests
before accepting work. Use `--previous` for the preceding publication.
Repeated restores create distinct detached checkouts. No process starts
automatically and no project code is run by PermeantOS. Git must be trusted,
including configured filters. The new clone points at the local standby.

## Scope and trust

- Exact UTF-8 repository-relative file paths only, including explicitly
  named ignored and untracked files. Name both sides of a rename. Up to
  256 paths and 8 MiB total file content. Preserve bytes, absence and
  executability, not the staging area, permissions, symlinks, hard links,
  directories, submodule state, unsaved buffers, agent history or KV caches.
- The snapshot uses the existing signed, encrypted USXF envelope with a
  workspace-specific prefix. It holds complete selected files, not a Git
  patch or a PAS1 model seed. The 64-byte key file permits both reading and
  writing. Use private paths outside the repository. Never put secrets in
  the task argument: it is visible in process listings and restore output.
- One local writer per state directory. Keep the key and state on a trusted
  filesystem. There is no rollback protection, distributed fencing, quorum,
  automatic agent selection or permission to replay external effects.
  Restoring an old checkpoint cannot undo previously executed actions.
