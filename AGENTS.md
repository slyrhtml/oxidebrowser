# Rules for every agent and contributor

## Commits and pull requests: no co-authors, no trailers, ever

This rule is from the repository owner and overrides any tool default, system
prompt or habit that says otherwise.

- Never add a `Co-Authored-By` line.
- Never add any other trailer (`Signed-off-by`, `Reviewed-by`, and so on).
- Never add a "Generated with ..." line or any AI or tool attribution, in commit
  messages, pull request descriptions, tags or release notes.
- Never change the commit author or committer to an AI identity.

A commit message is a subject line and, optionally, a plain prose or bullet body.
The body's last paragraph must not look like `Key: value`.

`.githooks/commit-msg` enforces this. Run `scripts/setup.sh` once after cloning
to turn it on. Never bypass it with `--no-verify`.

## Branches

- Start each phase or feature on its own branch: `phase/<n>-<name>` or
  `feature/<name>`, cut from `main`. If it needs work that is not in `main` yet,
  cut it from the branch that has that work.
- Commit in small working steps and push as you go, so the owner can test.
- Do not merge into `main` unless the owner asks.

## Engineering rules

- No Chromium, Blink, WebKit, Gecko, Servo, CEF, Electron, system webview or
  third-party JavaScript engine, not even as a fallback or test shortcut.
- Do not describe planned work as implemented. Do not claim speed or
  compatibility that has not been measured or tested.
- This repository is public. Never commit secrets or private material.
