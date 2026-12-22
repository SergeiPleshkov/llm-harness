import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const read = (name) => fs.readFileSync(new URL(`../../${name}`, import.meta.url), 'utf8');

test('the version of LLM Manager is in the changelog', () => {
  const version = read('manager/Cargo.toml').match(/^version = "(.+)"/m)[1];
  const headings = [...read('CHANGELOG.md').matchAll(/^## (\S+)/gm)].map((m) => m[1]);
  assert.ok(headings.includes(version), `add "## ${version} - <date>" to CHANGELOG.md`);
});
