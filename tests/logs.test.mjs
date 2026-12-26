/** 高亮只附加颜色，不改写 Nginx 原始字段或未知内容。 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { logParts } from '../frontend/src/logs.ts';

test('扩展 Combined 日志保留字段、转义、IPv6 和原始时间', () => {
  for (const [method, status, tone] of [
    ['GET', 200, 'success'], ['POST', 301, 'warning'], ['DELETE', 404, 'danger'], ['PUT', 502, 'critical'],
  ]) {
    const line = String.raw`2001:db8::1 - - [26/Dec/2026:09:57:17 +0800] "${method} /中文?q=1 HTTP/2.0" ${status} 23 "-" "agent\x22test" "example.com" 0.023 abc123`;
    const parts = logParts(line);
    assert.equal(parts.map(p => p.text).join(''), line);
    assert.equal(parts.find(p => p.text === String(status)).tone, tone);
    assert.ok(parts.find(p => p.text === method).tone);
    assert.equal(parts.find(p => p.text === '/中文?q=1').tone, 'warning');
  }
});

test('保留错误级别、未知格式和未受信任的原文', () => {
  for (const line of ['2026/12/26 09:57:00 [error] 12#12: *4 open failed', '<img src=x onerror=alert(1)>', '{"message":"旧日志"}', '']) {
    const parts = logParts(line);
    assert.equal(parts.map(p => p.text).join(''), line);
    if (line.includes('[error]')) assert.equal(parts.find(p => p.text === '[error]').tone, 'danger');
    else assert.deepEqual(parts, [{text:line}]);
  }
});
