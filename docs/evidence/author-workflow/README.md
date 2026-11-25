# Author workflow runs

`byron-studio --workflow` (see [../../author-workflow-92.md](../../author-workflow-92.md))
on release builds, unpacked from the archives the release workflow made.

| Run | Build | Result |
|---|---|---|
| [`linux-release/`](linux-release/) | Release, linux x86_64, self-hosted runner, xvfb. Release workflow run 45710830972 (PR #136) | 12 of 12 steps |
| [`windows-release/`](windows-release/) | Release, windows x86_64, hosted `windows-latest`. Same run | 12 of 12 steps |

Each folder holds:
- `report.txt`: one line per step.
- `evidence.txt`: the build and platform, the sizes and hashes of what was published, and the reference's fingerprints.
- `source-before.txt` and `source-after.txt`: the reference project's files before the fork and at the end; they are identical.

Hashes of the published Markdown differ between runs because those files carry the scene's id, which is new in every run. The HTML and DOCX carry no ids and hash the same on both platforms.
