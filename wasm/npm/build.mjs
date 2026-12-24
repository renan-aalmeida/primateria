// Fills pkg/ before `npm pack` and `npm publish`.
import { execSync } from 'node:child_process';
import { copyFileSync, readFileSync, rmSync } from 'node:fs';

const root = new URL('../../', import.meta.url);
const pkg = new URL('pkg/', import.meta.url);
const { version } = JSON.parse(readFileSync(new URL('package.json', import.meta.url)));
const crates = readFileSync(new URL('Cargo.toml', root), 'utf8').match(/^version = "(.+)"/m)[1];
if (version !== crates) throw new Error(`package.json says ${version}, Cargo.toml ${crates}`);

execSync('wasm-pack build .. --target web --release --no-pack --out-name primateria --out-dir npm/pkg', {
  cwd: new URL('.', import.meta.url),
  stdio: 'inherit',
});
// wasm-pack ignores everything in pkg/, and npm would leave it out of the package.
rmSync(new URL('.gitignore', pkg));
for (const name of ['LICENSE-MIT', 'LICENSE-APACHE']) copyFileSync(new URL(name, root), new URL(name, pkg));
// Of the fonts whose glyphs go into PDF files.
copyFileSync(new URL('formats/pdf/fonts/OFL.txt', root), new URL('LICENSE-OFL', pkg));
// Of the dictionary that Brotli starts with.
copyFileSync(new URL('formats/font/src/brotli/LICENSE', root), new URL('LICENSE-BROTLI', pkg));
