# primateria

Converts files in the browser, without a server: images, audio, data, documents and fonts, 63 formats in all. It is the WebAssembly build of [Primateria](https://github.com/renan-aalmeida/primateria), a converter written in safe Rust. One file of 4.5 MB, 1.9 MB compressed, and no dependencies.

[Try it on the demo page](https://renan-aalmeida.github.io/primateria/)

```bash
npm install primateria
```

## Use

```js
import init, { convert, probe, targets } from 'primateria';

await init(); // loads the module, once

const bytes = new Uint8Array(await file.arrayBuffer()); // from an <input type="file">
const from = probe(bytes, file.name.split('.').pop());  // 'png', 'docx', … or undefined
if (!from) throw new Error('not a format it knows');
const names = targets(from);                            // what it converts to: ['png', 'jpeg', …]

const webp = convert(bytes, 'webp');                    // a Uint8Array
const jpeg = convert(bytes, 'jpeg', { quality: 80, background: 'ffffff' });
const yaml = convert(bytes, 'yaml', { from: 'json' });
```

- **`convert(bytes, to, options?)`** returns the new file. The options are `quality` (1–100), `background` (for transparent pixels, as `RRGGBB`) `from`, the source format, and `tables`: with `true`, a document that becomes a spreadsheet or other data leaves out what is not in its tables, instead of failing with `would_lose_data`.
- **`probe(bytes, extension?)`** names the format of a file. Text formats have no signature, so give it the extension, and give what it finds to `convert` as `from`.
- **`targets(from)`** lists what a format converts to: the formats of its own class, PDF for images, documents for data, and data for documents.
- **`formats()`** lists every format of the build.

`convert` blocks while it works, a few seconds for a large photo. Call it in a Web Worker, as the [demo page](https://github.com/renan-aalmeida/primateria/blob/master/web/worker.js) does.

## Vite, webpack and Node

Vite and webpack 5 need no settings: they find the `.wasm` file and copy it to the build. With a bundler that does not, serve `primateria/primateria.wasm` yourself and give its address: `await init({ module_or_path: '/primateria.wasm' })`.

In Node 22 or later, read the module from the disk:

```js
import { readFile } from 'node:fs/promises';

await init({ module_or_path: await readFile(new URL(import.meta.resolve('primateria/primateria.wasm'))) });
```

## Errors

Errors are thrown as `Error`, with a code in the message: `primateria:<code>: <why>`.

| Code | Meaning |
|---|---|
| `unknown_format` | no format has the name given |
| `unsupported_format` | the file is of no known format |
| `class_mismatch` | the two formats are of different classes, such as an image to audio |
| `would_lose_data` | the target cannot hold something in the file, such as nested data in CSV |
| `unsupported_feature` | the file uses a part of its format that is not supported |
| `corrupt`, `limit_exceeded` | the file is damaged, or too large to convert safely |
| `invalid_option` | an option is out of range or of the wrong type |

What each format keeps, and the limits: [docs/formats.md](https://github.com/renan-aalmeida/primateria/blob/master/docs/formats.md). HEIC and AVIF are not in this package, because of patents on their codecs.

## License

[MIT](https://github.com/renan-aalmeida/primateria/blob/master/LICENSE-MIT) or [Apache-2.0](https://github.com/renan-aalmeida/primateria/blob/master/LICENSE-APACHE), at your option. The glyphs it puts into PDF files come from the Liberation and Noto fonts, under the [SIL Open Font License 1.1](https://github.com/renan-aalmeida/primateria/blob/master/formats/pdf/fonts/OFL.txt), which asks nothing of the PDF files. The dictionary of its Brotli comes from google/brotli, under the [MIT licence](https://github.com/renan-aalmeida/primateria/blob/master/formats/font/src/brotli/LICENSE).
