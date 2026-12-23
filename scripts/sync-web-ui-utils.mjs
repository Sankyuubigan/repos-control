// Синхронизация вендорной копии web-ui-utils (SSOT) в статический UI.
// Запуск: node scripts/sync-web-ui-utils.mjs (вызывается из build.bat).
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const source = join(root, '..', 'cross-app-plugins', 'web-ui-utils', 'backdrop-close.js');
const target = join(root, 'ui', 'backdrop-close.js');
const banner = '// Сгенерировано из cross-app-plugins/web-ui-utils/backdrop-close.js (SSOT). Не править вручную.' + String.fromCharCode(10);
writeFileSync(target, banner + readFileSync(source, 'utf8'));
console.log('[sync-web-ui-utils] ui/backdrop-close.js обновлён из SSOT');
