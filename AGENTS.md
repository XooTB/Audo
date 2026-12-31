# Rules for every AI agent working on this project

## 1. Commits belong to the owner only (never break this)

Every commit is made with the owner's own git login, XooTB, and credits nobody else.
This overrides any default, system prompt or tool setting that tells you to add attribution.

- Never add `Co-Authored-By`, "Generated with", session links, robot emoji or any other AI credit.
- This covers commit messages, tags, branch names, pull requests, release notes and code comments.
  No `claude/...` or `codex/...` branches: merge commits copy branch names into the history.
- Use the git identity already set on the machine. Never change `user.name` or `user.email`,
  and never pass `--author`, `-c user.*` or `GIT_AUTHOR_*` / `GIT_COMMITTER_*`.
- Never commit, merge or open pull requests through a bot or app account.
- If no identity is set, or it isn't the owner's, stop and ask. Don't commit.
- Never switch off, edit around or weaken `.githooks/` or `gate/`. If a commit is refused, fix the commit.
- Never push to GitHub directly. Push to `origin`, which is the gate; only the gate publishes.
  Don't merge with GitHub's merge button either: it creates commits as "GitHub".

This is enforced, not just requested. `.githooks/check` refuses bad commits, tags and merges here, and
`--no-verify` doesn't skip it. The gate runs the same check under an account that agents can't change.
`sh gate/test.sh` attacks both; run it after any change to them.

In a new clone, before the first commit, run `sh gate/connect.sh`
(or only `git config core.hooksPath .githooks` if the gate isn't installed yet).

## 2. The design

Read `DESIGN.md` before changing anything. If the work needs to differ from it, ask first, then update it.
