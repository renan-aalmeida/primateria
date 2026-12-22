// Converts off the main thread, so a large file does not freeze the page.
import init, { convert, probe, targets } from './pkg/primateria_wasm.js';

const ready = init();

onmessage = async ({ data: { job, file, from, to } }) => {
  try {
    await ready;
  } catch {
    return postMessage({ job, error: 'load' });
  }
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (!to) {
      const found = probe(bytes, file.name.split('.').pop());
      postMessage({ job, from: found, targets: found ? targets(found) : [] });
      return;
    }
    const start = performance.now();
    const output = convert(bytes, to, undefined, undefined, from);
    postMessage({ job, to, output, ms: performance.now() - start }, [output.buffer]);
  } catch (error) {
    postMessage({ job, error: String(error?.message ?? error) });
  }
};
