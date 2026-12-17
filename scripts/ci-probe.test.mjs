import test from 'node:test';
import assert from 'node:assert/strict';

test('CI failure probe for #876', () => assert.fail('Intentional failure for #876'));
