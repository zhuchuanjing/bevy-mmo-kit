# bevy_mmo_i18n

Runtime localization for games. Use a catalog per viewer and share a cache across
viewers of the same content. The default build uses only the Rust standard library.
Enable `bevy` for a Bevy 0.20 resource.

```sh
cargo add bevy_mmo_i18n --features bevy
```

```rust
use bevy_mmo_i18n::{Catalog, MemoryCache, language};

let language = language(["es-MX", "en"]).unwrap();
let mut catalog = Catalog::new("en", &language);
let mut cache = MemoryCache::default();
assert!(catalog.insert("es", "Play", "Jugar"));
assert_eq!(catalog.render(&cache, "Play", &[]).unwrap(), "Jugar");
assert_eq!(catalog.render(&cache, "Score: {0}", &["42"]).unwrap(), "Score: 42");
let batch = catalog.take(16).unwrap();
assert_eq!(batch.words(), ["Score: {0}"]);
// Pass the batch to your provider and return answers in the original order.
catalog.finish(&mut cache, batch, [Some("Puntos: {0}")]);
assert_eq!(catalog.render(&cache, "Score: {0}", &["73"]).unwrap(), "Puntos: 73");
```

Pass preferences in priority order, such as saved language, account language and
device languages. The helper reduces common region tags to the base language and
distinguishes `zh-Hant` from `zh`. For region-specific catalogs, pass your exact
keys directly to `Catalog::new` and `select`.

Keep original templates in your UI model. Render them when their arguments or
the catalog revision change. Each viewer has one outstanding batch and a queue
of up to 2,048 unique misses. Use the same catalog to finish each batch. After a
timeout, finish with no answers and schedule your own retry. Switching languages
invalidates outstanding batches. Inserted terms have priority over cached
answers. The caller decides when to redraw other viewers of a shared cache.

Only numbered fields like `{0}` are supported. Values are interpolated once.
Answers can reorder fields but cannot add or remove them. Keep user input out of
templates, supply private values through arguments, and render the result as plain
text. Validate template IDs and authorize requests on your server. Supply your
own transport, rate limits and provider credentials on the server. Scope caches
by application and content version. Implement `Cache` for custom storage.

## Browser interface

Serve `BROWSER_MODULE` or the packaged `web/i18n.js` as a JavaScript module.
It works before the game starts and needs no Wasm instance.

```js
import {Catalog, language, template} from "./i18n.js";
const catalog = new Catalog("en", language(navigator.languages) || "en");
const {source, args} = template("Score: 42", /[0-9]+/g);
label.textContent = catalog.render(source, args);
const batch = catalog.take(16, 2048);
if (batch) {
    // fetchTranslations is supplied by the host and returns ordered answers.
    const answers = await fetchTranslations(batch.language, batch.words).catch(() => []);
    catalog.finish(batch, answers);
    label.textContent = catalog.render(source, args);
}
```

The optional third constructor argument is a shared cache with `get(language,
source)` and `put(language, source, value)`. Supply the size limit in UTF-16
code units and allow room for the longest individual template. Empty string
answers mark unknown templates, so the host can try parts of a dynamic line.
Missing or invalid answers stay suppressed until `retry()`. Use `reset()` to
cancel pending work on disconnect. Call `select()` to change language.

Run `cargo test -p bevy_mmo_i18n --all-features` and
`node --test tests/browser.mjs` from this directory.

## Label layout and browser text

Use measured advances in thousandths of an em, indexed by Unicode code point.
Unmeasured characters occupy one em. This estimates label size before shaping.
Start each measurement with the design size so shorter translations can grow back.

```rust
use bevy_mmo_i18n::GlyphWidths;
let metrics = GlyphWidths(&[]);
assert!(metrics.fits("Play", 4., 1, false));
assert_eq!(metrics.size("Play", 18., 65., 20., 1.25, false), 16.);
```

For browser labels, call `observeText([panel], translate, "[data-private]")`
with a synchronous function that returns plain text. Call the returned object's
`refresh()` initially and after changing languages or receiving translations.
It watches text changes, inserted nodes and the removal of the hidden attribute.
Call `disconnect()` when removing the panel. Keep sensitive content outside
observed regions or exclude it with the selector before insertion.
Run `node --test tests/dom.cjs` with Chrome and Playwright installed.
