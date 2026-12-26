/** 每个查看器独立管理游标、追踪开关和数据窗口，离开页面时释放请求与计时器。 */
import { onScopeDispose, ref, shallowRef, watch, type Ref } from "vue";
import { api } from "./api";
import { notify } from "./feedback";
import { logParts } from "./logs";

/** 后端仅在完整行末尾推进游标。 */
interface LogBatch {
  cursor: string | null;
  lines: string[];
  reset: boolean;
  skipped: boolean;
}

/** 即使两行内容完全一样，也按各自到达顺序保留独立的 DOM 节点。 */
export interface LogLine {
  id: number;
  text: string;
  parts: ReturnType<typeof logParts>;
}

/** 连续追踪同时限制行数和文本长度，防止少数超长请求长期占用大量内存。 */
function windowed(lines: LogLine[], limit: number) {
  let start = lines.length;
  let remaining = 2 * 1024 * 1024;
  while (start > 0 && lines.length - start < limit) {
    remaining -= lines[start - 1]!.text.length + 1;
    if (remaining < 0) break;
    start--;
  }
  return lines.slice(start);
}

/** 首次读取失败由用户重试，追踪中断保留内容并自动重连，同一轮故障只通知一次。 */
export function useLogs(
  site: Ref<string | undefined>,
  kind: Ref<string>,
  limit: Ref<number>,
) {
  const lines = shallowRef<LogLine[]>([]);
  const paused = ref(false);
  const loaded = ref(false);
  const failed = ref(false);
  const skipped = ref(false);
  let cursor: string | null = null;
  let sequence = 0;
  let timer: number | undefined;
  let pending: AbortController | undefined;

  /** 取消后即使请求迟到也不会覆盖新页面的内容。 */
  function stop() {
    window.clearTimeout(timer);
    pending?.abort();
  }

  /** 按上次成功读取的位置追加，上一请求结束后才安排下一次。 */
  async function read() {
    stop();
    const controller = new AbortController();
    pending = controller;
    const query = new URLSearchParams({
      kind: kind.value,
      limit: String(limit.value),
    });
    if (site.value) query.set("site", site.value);
    if (cursor) query.set("cursor", cursor);
    try {
      const batch = await api<LogBatch>(
        "logs?" + query,
        "GET",
        undefined,
        controller.signal,
      );
      if (controller.signal.aborted) return;
      if (batch.reset || batch.lines.length) {
        const added = batch.lines.map((text) => ({
          id: ++sequence,
          text,
          parts: logParts(text),
        }));
        const next = batch.reset ? added : lines.value.concat(added);
        lines.value = windowed(next, limit.value);
        skipped.value =
          batch.skipped ||
          lines.value.length < Math.min(next.length, limit.value);
      }
      cursor = batch.cursor;
      loaded.value = true;
      failed.value = false;
    } catch (cause) {
      if (controller.signal.aborted) return;
      if (!failed.value) notify(cause);
      failed.value = true;
    } finally {
      if (!controller.signal.aborted && loaded.value && !paused.value)
        timer = window.setTimeout(read, 2000);
    }
  }

  /** 切换日志源或条数后重新定位，暂停期间只读取一次新选项。 */
  function restart() {
    cursor = null;
    lines.value = [];
    loaded.value = failed.value = skipped.value = false;
    void read();
  }

  /** 暂停时保留已确认的游标，继续后立即补取遗漏的完整行。 */
  function toggle() {
    paused.value = !paused.value;
    if (paused.value) stop();
    else void read();
  }
  watch([site, kind, limit], restart, { immediate: true });
  onScopeDispose(stop);
  return { lines, paused, loaded, failed, skipped, restart, toggle };
}
