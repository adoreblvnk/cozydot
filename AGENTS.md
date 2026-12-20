# AGENTS.md

## General principles
<!-- https://x.com/MarcosHernanz/status/2083954734487212511 -->

- Do not preserve backward compatibility. Remove obsolete paths instead of adding compatibility layers, fallbacks, or migrations.
- Choose the simplest implementation that fully meets the current requirements. Avoid speculative abstractions, configuration, and indirection.
- Grow the system in layers. Start from the smallest version that works end to end, and add each new capability on top of a product that already works. Never trade a working product for unfinished complexity.
- Keep components modular and concerns clearly separated.
- Prefer established, well-maintained libraries when they reduce overall complexity or improve reliability. Do not reimplement common functionality without a clear reason.
- Lean on the dependencies already in the project before writing your own implementation or adding packages. Do not assume a library lacks a capability without checking its documentation and types.
- Make architectural decisions for the long term. Do not accept a stopgap that only works for now and is meant to be replaced later.
- Study how established products solve the problem before designing a solution. Adopt their proven patterns and conventions rather than inventing an approach from scratch.

## Project conventions

- When adapting official documentation or an established implementation, preserve its structure and line order where practical. Make the smallest project-required diff, keep local terminology, cite the source, and explain only non-obvious deviations.

## cozydot conventions

- Preserve upstream-documented names, values, paths, and identifiers so users can understand, troubleshoot, and maintain installed software from official documentation alone, without depending on cozydot. Shorten names when no precision is lost.

## Code style

- Order modules, functions, and statements top-down (entrypoint -> callers -> helpers in call order).
- Inline helpers used only once, unless keeping a separate function improves readability (eg 1 function per stage).
- Never wrap method or iterator chains across multiple lines. Rewrite them as a plain `for` loop or named local variables.
- Extract long argument lists into variables so operation calls remain short.
- Keep assignments on 1 line. Extract a meaningful intermediate variable instead of leaving `=` at the end of a line.
- Keep comments plain, natural, and directly useful. State the purpose first before how it works or giving an optional example, clarify non-obvious paths or pitfalls a human reader could misread, and leave out terse AI shorthand, words like `keyed`, and implementation details in doc comments.
- Avoid sentence case and trailing periods in comments.
- Use numerals instead of spelling out numbers.
- Prefer `&` / `/` over `and` / `or` in comments.
- Write comments in code-reading order, eg `// sort snaps so snapd, bare & core are last`.
- Prefer readability over brevity. Use plain `match`, `if`, loops, and local variables instead of multi-line closures or wrapped macros, even if it takes more lines.
- In structured configs (JSON, YAML, TOML), collapse mappings and sequences onto 1 line when under 80 characters.
- Question every check, abstraction, and comment. Remove anything no longer necessary or guarding against unrealistic states.
- Write code, comments, and tests for the final reader, never draft history. Describe and test what exists today, not what it replaced or how it changed from old behavior.
- Never use semicolons in user-facing messages. Write plain natural English instead.
- Start every non-trivial `.rs` file with a brief `//!` module description.
- Never put `#[cfg(test)]` unit tests inside `src/`. Place all purposeful tests under `tests/`.

## Notes

we're using brew on linux >v7.0.0 which supports casks

use:
- task tool
- web_search tool
- memory tool
- gh cli (prefer repos with most recent commit at most 3 mths old)
- excalidraw cli (with mermaid)
