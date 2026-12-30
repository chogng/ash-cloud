import { readFileSync } from 'node:fs';
import { build } from 'esbuild';

// Ship dependency notices in the same asset as the code, including offline builds.
const licenses = new Map();
for (const dep of ['react', 'react-dom', 'scheduler', 'lucide-react']) {
  const license = readFileSync('node_modules/' + dep + '/LICENSE', 'utf8').replaceAll('\r\n', '\n').trim();
  licenses.set(license, [...(licenses.get(license) || []), dep]);
}
const notices = Array.from(licenses, ([license, packages]) => packages.join(', ') + '\n' + license);
await build({
  entryPoints: ['src/main.tsx'],
  bundle: true,
  minify: true,
  charset: 'utf8',
  target: 'es2022',
  format: 'esm',
  legalComments: 'eof',
  footer: { js: '/*!\n' + notices.join('\n\n').replaceAll('*/', '* /') + '\n*/' },
  outfile: 'dist/app.js',
});
