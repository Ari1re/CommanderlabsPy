// Copy the offline OCR engine (Tesseract.js worker, its WebAssembly core and
// the English model) into public/ocr, so card scanning works with no
// internet on every platform. Runs before `vite` and `vite build`.
import { copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const nm = join(root, 'node_modules');
const out = join(root, 'public', 'ocr');
mkdirSync(out, { recursive: true });
const files = [
  [join(nm, 'tesseract.js', 'dist', 'worker.min.js'), 'worker.min.js'],
  // The worker picks the fastest core this device supports.
  [join(nm, 'tesseract.js-core', 'tesseract-core-relaxedsimd-lstm.wasm.js'), 'tesseract-core-relaxedsimd-lstm.wasm.js'],
  [join(nm, 'tesseract.js-core', 'tesseract-core-simd-lstm.wasm.js'), 'tesseract-core-simd-lstm.wasm.js'],
  [join(nm, 'tesseract.js-core', 'tesseract-core-lstm.wasm.js'), 'tesseract-core-lstm.wasm.js'],
  [join(nm, '@tesseract.js-data', 'eng', '4.0.0_best_int', 'eng.traineddata.gz'), 'eng.traineddata.gz'],
];
for (const [from, name] of files) {
  if (!existsSync(from)) {
    console.error(`copy-ocr: missing ${from} (run npm install)`);
    process.exit(1);
  }
  copyFileSync(from, join(out, name));
}
console.log(`copy-ocr: ${files.length} files → public/ocr`);
