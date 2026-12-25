# Domain Docs

How the engineering skills should read this repo's domain documentation
when they explore the code.

This repo does not use the skills' default layout (`GLOSSARY.md` at the
root, ADRs in `docs/adr/`). Its domain docs already exist under `docs/`:

| The skills ask for | In this repo |
|---|---|
| `GLOSSARY.md` | [`docs/glossary.md`](../glossary.md) |
| ADRs (`docs/adr/`) | [`docs/plan.md`](../plan.md): the agreed decisions and why. [`docs/plan-next.md`](../plan-next.md): what is planned, with open questions |
| What is built | [`docs/design.md`](../design.md). The "Design" column of the glossary points to its sections |

Single context: one glossary for the whole workspace.

## Before exploring, read these

- **`docs/glossary.md`**: the words of the code and the docs.
- **`docs/plan.md`**: the decisions that touch the area you are about to
  work in. Section 7a lists what is done.
- **`docs/design.md`**: the sections the glossary names for your terms.
- **`docs/adr/`**: does not exist today. If it appears, read the ADRs that
  touch your area.

## Do not create a second glossary

Never create a `GLOSSARY.md` at the repo root. When `/domain-modeling`
settles a new term, add a row to the right table of `docs/glossary.md`,
with its `design.md` section.

A new decision goes into `docs/plan.md`. `docs/design.md` is not changed
in each commit, as `CLAUDE.md` says: it catches up in a docs commit of
its own. Write a file
in `docs/adr/` only when the project owner asks for one.

## Use the glossary's vocabulary

When your output names a domain concept (in an issue title, a refactor
proposal, a hypothesis, a test name), use the term as `docs/glossary.md`
defines it. Do not drift to synonyms.

If the concept you need is not in the glossary yet, that is a signal:
either you are inventing language the project does not use (reconsider) or
there is a real gap (note it for `/domain-modeling`).

## Flag conflicts with the plan

If your output contradicts a decision in `docs/plan.md` or one of the
rules in `CLAUDE.md`, say so openly instead of silently overriding it:

> _Contradicts plan.md section 3 (no change spans an `.await`), but worth
> reopening because…_
