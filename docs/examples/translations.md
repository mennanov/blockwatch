# Translations

Each locale file repeats the keys of the main one, usually `en.json`. A key added in English and missing in French
shows English text, or the raw key. A key renamed in English keeps its old name in every translation. A
placeholder renamed in one file reaches the screen as is, such as `{{typ}}`.

| Example                                   | Bug                                                                            | Stacks                     |
|-------------------------------------------|--------------------------------------------------------------------------------|----------------------------|
| [Locale keys](#locale-keys)               | `fr.json` lacks a key from `en.json`, or keeps one that English renamed        | next-intl, i18next, Fluent |
| [Placeholders](#placeholders)             | `pl.json` has `{{typ}}` where `en.json` has `{{type}}`, so users see `{{typ}}` | i18next, Fluent            |
| [Configured locales](#configured-locales) | `messages/es.json` exists, but the app's `locales` list lacks `es`             | next-intl, Paraglide       |
| [Translated READMEs](#translated-readmes) | `README.zh-CN.md` keeps an install command that `README.md` dropped            | Any                        |

## Locale keys

Every locale file has the keys of `en.json`, and no others. This example uses the `messages/` folder of next-intl.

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

Fails: `fr.json` lacks `auth.signOut`, and it has `auth.signIn.subtitle`, which `en.json` doesn't.

Translations are often behind English on purpose. To fail on stray keys and only warn on untranslated ones, use two
rules:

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

- i18next has its own check: `npx i18next-cli status` lists missing keys, and `npx i18next-cli sync` removes the keys
  that English no longer has.
- For TypeScript locale files, use `target = 'locales/*.ts#/messages'`. Each file needs the same named export, because
  `export default {...}` can't be a target.

### Plural keys

i18next adds a suffix to plural keys, and languages differ in how many forms they need. Polish has `_few` and `_many`,
which English lacks. A pattern that drops the suffix compares the keys without it.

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

Fails: `pl.json` lacks `tracks.toggle`. Its `selected_few` and `selected_many` keys pass, because the pattern reads
both as `selected`.

### Fluent

Fluent files, common in Rust apps, hold one message on each line that starts with its ID.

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

Fails: `pl/app.ftl` lacks `scan-done`, and it still has `scan-finished`, which English renamed.

- The pattern skips `#` comments, and terms such as `-brand-name`, whose IDs start with `-`.

## Placeholders

A translator can rename a placeholder by mistake, as in `{{typ}}` for `{{type}}`, or keep one that English renamed.
The code passes only the names that English uses. i18next then shows the unknown placeholder as is.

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

Fails: `pl.json` has `{{typ}}`, which `en.json` doesn't. Polish users see "Przełącz ścieżki {{typ}}".

- `same-as-mode = 'subset'` lets a translation omit a placeholder, such as `{{count}}` in a plural form that writes
  the number in words.
- The rule compares all the placeholders of a file, not key by key. A placeholder that moves to another key passes.
- For Fluent variables, use `same-as-pattern = '\{ *\$(?P<value>[\w-]+)'`.

## Configured locales

The app's list of locales and the locale files must match. A new file that the list lacks never loads. next-intl:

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

Suppose the repository also has `messages/es.json`.

Fails: `locales` lacks `"es"`.

### Paraglide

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

Suppose the repository has `messages/en.json`, `messages/de.json` and `messages/es.json`.

Fails: `locales` lacks `"es"`, and it has `"fr"`, which has no file.

## Translated READMEs

A translated README copies the install commands of the English one. When the English README drops a command, the
translations keep it, and readers in other languages run a command that no longer works.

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

Fails: `README.zh-CN.md` has `cargo install --git https://github.com/acme/tool`, which `README.md` no longer has.

- The pattern reads the install and `curl` lines and drops the comment at the end of each. Translators change
  the comments, but not the commands.
- A new command in `README.md` fails too, until each translation has it.
- `README.*.md` matches each translation, such as `README.ja.md`. Use `docs/README_*.md` if they live in `docs/`.

---

← [Examples](README.md) · [README](../../README.md)
