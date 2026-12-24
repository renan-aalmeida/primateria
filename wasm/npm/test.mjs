// Run in a project that has the packed package installed.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import init, { convert, formats, probe, targets } from 'primateria';

await init({ module_or_path: await readFile(new URL(import.meta.resolve('primateria/primateria.wasm'))) });

const bytes = (text) => new TextEncoder().encode(text);
const text = (file) => new TextDecoder().decode(file);
const json = bytes('{"a":[1,2]}');

assert.equal(formats().length, 59); // the number in README.md and package.json
assert.equal(probe(json, 'json'), 'json');
assert(targets('json').includes('yaml'));
for (const options of [undefined, null, {}, { from: 'json' }, { from: undefined }]) {
  assert.equal(text(convert(json, 'yaml', options)), 'a:\n  - 1\n  - 2\n');
}

// A PNG of one pixel that is not opaque, so `background` shows in the JPEG.
const png = Uint8Array.from(
  atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=='),
  (c) => c.charCodeAt(0),
);
const jpeg = (options) => text(convert(png, 'jpeg', options));
assert.notEqual(jpeg({ quality: 1 }), jpeg({ quality: 100 }));
assert.notEqual(jpeg({ background: '000000' }), jpeg({ background: 'ffffff' }));

// A document gives its tables, and what is around them only stays out when asked.
const page = bytes('Text.\n\n| a |\n|---|\n| 1 |\n');
assert(targets('markdown').includes('xlsx') && targets('xlsx').includes('docx'));
assert.equal(text(convert(page, 'csv', { from: 'markdown', tables: true })), 'a\r\n1\r\n');

const fails = (code, ...args) => assert.throws(() => convert(...args), { message: new RegExp(`^primateria:${code}: `) });
fails('unknown_format', json, 'nope');
fails('unknown_format', json, 'yaml', { from: 'nope' });
fails('invalid_option', png, 'jpeg', { quality: 101 });
fails('invalid_option', png, 'jpeg', { background: 'zz' });
fails('invalid_option', png, 'jpeg', { background: 0xffffff });
fails('invalid_option', json, 'yaml', { from: 5 });
fails('invalid_option', page, 'csv', { from: 'markdown', tables: 'yes' });
fails('class_mismatch', png, 'wav');
fails('would_lose_data', page, 'csv', { from: 'markdown' });
fails('would_lose_data', bytes('[{"a":{"b":1}}]'), 'csv', { from: 'json' });
fails('unsupported_format', new Uint8Array([255, 0, 1, 2]), 'png');
console.log('ok');
