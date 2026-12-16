# Translation files

## Translation file format

```text
<!>ID<#>2
<!>NAME<#>City
<!>IN-GAME DISPLAYED NAME: City<#>Ciudad
Welcome!<#>¡Bienvenidos!
First floor\#Second floor<#>Primera planta\#Segunda planta
Exit<#>Salida<#>Salir
```

Edit the text **after** `<#>`. Leave it empty to keep the original. Use `\#` for a line break, including consecutive breaks for blank lines. Append and purge retain multiple variants. Writing uses the last nonempty one, so `Exit` becomes `Salir`.

- **Comments:** keep `<!>` headers intact. Translate the displayed name after its separator. Custom comments follow the next entry and move forward if it is purged.
- **Sections:** start each section with a unique `<!>ID`. Invalid or repeated IDs fail the read. Rows before the first ID are ignored. A leading UTF-8 BOM is accepted.
- **Missing separator:** the row is skipped on write and kept as a comment on append or purge.
- **Repeated rows:** within one scope the last translated copy wins. All comments are kept.
- **Event context:** set `map_events` to record event IDs, names and positions. With duplicates allowed, an event ID starts a scope and an empty ID returns to map scope. Append preserves existing event headers.

`DuplicateMode::Allow` (default) lets the same text vary by section or event. `DuplicateMode::Remove` keeps the first occurrence and applies one translation across the file. This affects maps and database entries. System, scripts, plugins and RM2K terms retain their sections.

If the game contains a literal marker, choose unused strings **before processing**. Markers are process-wide. Use `set_markers(separator, line_break, comment_prefix)` for all three or `set_line_separator`, `set_line_break` and `set_comment_prefix` individually. For user input, `try_set_markers` returns `Error::InvalidMarker` without changing the current settings.

## .rvpacker-ignore

Place this file beside the translations and set `BaseFlags::Ignore` on read. A missing file counts as empty. To collect untranslated rows, purge with `BaseFlags::CreateIgnore`. This merges existing exclusions and stops before editing translations if the ignore file is unreadable.

```text
<!>Ignore Entry<#>Items: 1
Torch
<!>Glob<#>*soul
<!>Ignore Entry<#>Weapons: 1
makeshift2
```

- Each header selects a file kind and entry ID. Use RM2K names such as `Rm2kItems: 1` for 2000/2003.
- Plain lines match exactly. In a `Glob` line, `*` matches any sequence and `?` matches one character. There is no comment syntax. Blank lines and text before the first header are ignored.
- Purge writes IDs even when duplicates are removed. In that mode, exclusions apply file-wide where entries share translations.

[Worked ignore file](../examples/.rvpacker-ignore)
