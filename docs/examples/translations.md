# Translations

| Example                                   | Catches                                                              | Stacks                     |
|-------------------------------------------|----------------------------------------------------------------------|----------------------------|
| [Locale keys](#locale-keys)               | `fr.json` is missing a key from `en.json` or keeps a renamed one     | next-intl, i18next, Fluent |
| [Placeholders](#placeholders)             | `pl.json` has `{{typ}}` instead of `{{type}}`                        | i18next, Fluent            |
| [Configured locales](#configured-locales) | `messages/es.json` exists, missing from app's `locales` list         | next-intl, Paraglide       |
| [Translated READMEs](#translated-readmes) | `README.zh-CN.md` keeps an install command dropped from `README.md`  | Any                        |

## Locale keys

Match keys in `messages/*.json` to `messages/en.json`.

**messages/en.json**:

```json
{
  "auth": {
    "signIn": { "title": "Sign in" },
    "signOut": "Sign out"
  }
}
```

**messages/fr.json**:

```json
{
  "auth": {
    "signIn": { "title": "Connexion", "subtitle": "Bienvenue" }
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
```

Fails: `fr.json` is missing `auth.signOut` and has extra key `auth.signIn.subtitle`.

To error on extra keys and only warn on missing translations:

```toml
[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
same-as-mode = 'subset'

[[block]]
target = 'messages/*.json'
same-as = 'messages/en.json'
same-as-symbols = 'paths'
severity = 'warning'
```

- For i18next, `npx i18next-cli status` and `npx i18next-cli sync` also check and prune keys.
- For TypeScript locale files, use `target = 'locales/*.ts#/messages'` (requires a named export; `export default` can't
  be targeted).

### Plural keys

Strip i18next plural suffixes before comparing keys.

**locales/en.json**:

```json
{
  "tracks": {
    "toggle": "Toggle {{type}} tracks",
    "selected_one": "{{count}} track selected",
    "selected_other": "{{count}} tracks selected"
  }
}
```

**locales/pl.json**:

```json
{
  "tracks": {
    "selected_one": "Wybrano {{count}} ścieżkę",
    "selected_few": "Wybrano {{count}} ścieżki",
    "selected_many": "Wybrano {{count}} ścieżek",
    "selected_other": "Wybrano {{count}} ścieżki"
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'locales/*.json'
same-as = 'locales/en.json'
same-as-symbols = 'paths'
same-as-pattern = '^(?P<value>.+?)(?:_(?:zero|one|two|few|many|other))?$'
```

Fails: `pl.json` is missing `tracks.toggle`. `selected_few` and `selected_many` pass as `selected`.

### Fluent

Match `.ftl` message IDs to `i18n/en-US/app.ftl`.

**i18n/en-US/app.ftl**:

```ftl
scan-start = Start scan
scan-done = Found { $count } duplicates
```

**i18n/pl/app.ftl**:

```ftl
scan-start = Rozpocznij skanowanie
scan-finished = Znaleziono { $count } duplikatów
```

**blockwatch.toml**:

```toml
[[block]]
target = 'i18n/*/app.ftl'
same-as = 'i18n/en-US/app.ftl'
same-as-pattern = '^(?P<value>[a-zA-Z][\w-]*) ='
```

Fails: `pl/app.ftl` is missing `scan-done` and still has `scan-finished`.

- Skips `#` comments and terms starting with `-` (like `-brand-name`).

## Placeholders

Catch typos or renamed `{{placeholder}}` names in translations.

**locales/en.json**:

```json
{
  "tracks": {
    "toggle": "Toggle {{type}} tracks",
    "selected_one": "{{count}} track selected",
    "selected_other": "{{count}} tracks selected"
  }
}
```

**locales/pl.json**:

```json
{
  "tracks": {
    "toggle": "Przełącz ścieżki {{typ}}",
    "selected_one": "Wybrano jedną ścieżkę",
    "selected_other": "Wybrano {{count}} ścieżki"
  }
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'locales/*.json'
same-as = 'locales/en.json'
same-as-mode = 'subset'
same-as-pattern = '\{\{(?P<value>\w+)\}\}'
```

Fails: `pl.json` has `{{typ}}`, which isn't in `en.json`.

- `same-as-mode = 'subset'` allows omitting placeholders (such as writing a number in words instead of `{{count}}`).
- Compares placeholders per file, not per key.
- For Fluent variables, use `same-as-pattern = '\{ *\$(?P<value>[\w-]+)'`.

## Configured locales

Match next-intl's `locales` array to `messages/*.json`.

**src/i18n/routing.ts**:

```ts
import { defineRouting } from "next-intl/routing";

export const routing = defineRouting({
  // <block same-as-paths="messages/*.json" same-as-pattern='(?P<value>[\w-]+)(?:"|\.json)'>
  locales: ["en", "de", "fr"],
  // </block>
  defaultLocale: "en",
});
```

With `messages/es.json` on disk: fails because `locales` is missing `"es"`.

### Paraglide

Match `project.inlang/settings.json#/locales` to `messages/*.json`.

**project.inlang/settings.json**:

```json
{
  "baseLocale": "en",
  "locales": ["en", "de", "fr"]
}
```

**blockwatch.toml**:

```toml
[[block]]
target = 'project.inlang/settings.json#/locales'
same-as-paths = 'messages/*.json'
same-as-pattern = '(?P<value>[\w-]+)(?:"(?:[,\]]|$)|\.json)'
```

With `messages/en.json`, `messages/de.json`, and `messages/es.json` on disk: fails because `"es"` is missing and `"fr"`
has no file.

## Translated READMEs

Match install commands in translated READMEs to `README.md`.

**README.md**:

````markdown
# tool

## Install

```sh
brew install acme/tap/tool
curl -fsSL https://acme.dev/install.sh | sh   # Linux
```
````

**README.zh-CN.md**:

````markdown
# tool

## 安装

```sh
brew install acme/tap/tool
cargo install --git https://github.com/acme/tool   # 从源码构建
curl -fsSL https://acme.dev/install.sh | sh   # Linux
```
````

**blockwatch.toml**:

```toml
[[block]]
target = 'README.*.md'
same-as = 'README.md'
same-as-pattern = '^(?P<value>(?:brew|cargo|npm|pip|go) install [^#\n]*?|curl [^#\n]*?)\s*(?:#.*)?$'
```

Fails: `README.zh-CN.md` still has `cargo install --git https://github.com/acme/tool`.

- Drops trailing `# ...` comments so translated comments don't trigger mismatches.
- Also fails when a new command in `README.md` is missing from a translation.
- If translations live in `docs/`, change `target` to `docs/README_*.md`.

---

← [Examples](README.md) · [README](../../README.md)
