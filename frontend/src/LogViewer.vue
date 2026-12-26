<script setup lang="ts">
/** Nginx 和单站日志共用原文查看器，阅读历史时冻结显示窗口并继续接收新行。 */
import {
  computed,
  nextTick,
  onMounted,
  onBeforeUnmount,
  ref,
  shallowRef,
  toRef,
  watch,
} from "vue";
import { VeyButton, VeyInput, VeySelect } from "@veydeck/vue";
import { t } from "./i18n";
import { useLogs, type LogLine } from "./useLogs";

const props = defineProps<{ site?: string }>();
const kind = ref("access");
const limit = ref(100);
const keyword = ref("");
const filter = computed(() => keyword.value.trim().toLowerCase());
const kinds = computed(() => [
  {
    value: "access",
    label: props.site ? t("访问日志") : t("未匹配网站的访问日志"),
  },
  {
    value: "error",
    label: props.site ? t("错误日志") : t("Nginx 运行错误日志"),
  },
]);
const limits = computed(() =>
  [100, 200, 500, 1000].map((count) => ({
    value: count,
    label: t("最近 {count} 条", { count }),
  })),
);
const { lines, loaded, failed, paused, skipped, restart, toggle } = useLogs(
  toRef(props, "site"),
  kind,
  limit,
);
const viewport = ref<HTMLElement>();
const snapshot = shallowRef<LogLine[]>();
const unread = ref(0);
const displayed = computed(() => snapshot.value ?? lines.value);
/** 仅对内存中的原始行做不区分大小写的字面量匹配。 */
const matches = (line: LogLine) =>
  !filter.value || line.text.toLowerCase().includes(filter.value);
const visible = computed(() => displayed.value.filter(matches));

/** 只改变纵向阅读位置，保留横向滚动以便连续检查长行中的同一字段。 */
function latest() {
  snapshot.value = undefined;
  unread.value = 0;
  void nextTick(() => {
    const el = viewport.value;
    if (el && !snapshot.value) el.scrollTop = el.scrollHeight;
  });
}

/** 向上翻阅时保留完整窗口，避免滚动淘汰最老的行导致阅读位置跳动。 */
function onScroll() {
  const el = viewport.value;
  if (!el) return;
  if (el.scrollHeight - el.clientHeight - el.scrollTop <= 2) {
    if (snapshot.value) latest();
  } else if (!snapshot.value) {
    snapshot.value = lines.value;
  }
}
// 日志区域高度变化后继续贴底，向上翻阅时不改变阅读位置。
let observer: ResizeObserver;
onMounted(() => {
  observer = new ResizeObserver(() => {
    const el = viewport.value;
    if (!el) return;
    if (!snapshot.value) el.scrollTop = el.scrollHeight;
  });
  observer.observe(viewport.value!);
});
onBeforeUnmount(() => observer.disconnect());

watch(lines, (next, previous) => {
  if (!snapshot.value) return latest();
  const last = previous.at(-1)?.id ?? 0;
  unread.value += next.filter((line) => line.id > last && matches(line)).length;
});
watch([kind, () => props.site], () => {
  keyword.value = "";
  if (viewport.value) viewport.value.scrollLeft = 0;
});
watch([kind, limit, filter, () => props.site], latest);
watch(paused, (value) => {
  if (!value) latest();
});
</script>

<template>
  <section class="log-viewer" :class="{ 'site-logs': site }">
    <div class="log-toolbar" data-ui="log-toolbar">
      <VeySelect
        v-model="kind"
        :options="kinds"
        :aria-label="t('日志类型')"
        :title="kinds.find((item) => item.value === kind)?.label"
        :data-ui="site ? 'site-log-kind' : 'engine-log-kind'"
      />
      <VeyInput
        v-model="keyword"
        class="search"
        :placeholder="t('搜索日志')"
        :aria-label="t('搜索日志')"
        data-ui="log-search"
      />
      <VeySelect
        v-model="limit"
        :options="limits"
        :aria-label="t('显示条数')"
        data-ui="log-limit"
      />
      <VeyButton :disabled="!loaded" data-ui="log-follow" @click="toggle">
        {{ paused ? t("继续追踪") : t("暂停追踪") }}
      </VeyButton>
    </div>
    <div
      class="output"
      ref="viewport"
      data-ui="log-output"
      tabindex="0"
      role="region"
      :aria-label="t('日志内容')"
      @scroll="onScroll"
    >
      <div v-if="!loaded" class="region-state">
        <VeyButton v-if="failed" data-ui="retry-logs" @click="restart">{{
          t("重试")
        }}</VeyButton>
        <span v-else role="status">{{ t("正在读取日志…") }}</span>
      </div>
      <div v-else-if="!visible.length" class="region-state" data-ui="empty-log">
        {{ filter ? t("没有匹配的日志") : t("暂无日志") }}
      </div>
      <pre
        v-else
        data-ui="log-text"
      ><span v-for="line in visible" :key="line.id" v-memo="[line.id]" data-slot="log-line"><span v-for="(part, index) in line.parts" :key="index" :class="part.tone">{{part.text}}</span>{{"\n"}}</span></pre>
    </div>
    <div v-if="loaded" class="log-status" data-ui="log-status">
      <span class="tracking" :class="{ waiting: paused || failed }">{{
        paused ? t("已暂停") : failed ? t("正在重连") : t("正在追踪")
      }}</span>
      <span v-if="skipped" class="warning">{{
        t("已跳过超出上限的日志")
      }}</span>
      <VeyButton
        v-if="snapshot"
        size="small"
        data-ui="log-latest"
        @click="latest"
      >
        {{
          unread ? t("有 {count} 条新日志", { count: unread }) : t("返回最新")
        }}
      </VeyButton>
      <span class="count">{{
        filter
          ? t("匹配 {count} / {total} 条", {
              count: visible.length,
              total: displayed.length,
            })
          : t("已显示 {count} 条", { count: visible.length })
      }}</span>
    </div>
  </section>
</template>

<style scoped>
.log-viewer {
  height: 100%;
  min-width: 0;
  display: grid;
  grid-template-rows: auto minmax(0, 1fr) auto;
  gap: var(--vdl-space-3);
}
.site-logs {
  height: clamp(260px, calc(85vh - 230px), 560px);
}
.log-toolbar {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(130px, 1fr) 136px max-content;
  align-items: center;
  gap: var(--vdl-space-2);
}
.log-toolbar > * {
  min-width: 0;
}
.log-toolbar :deep(.vl-select-label) {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.output {
  min-width: 0;
  overflow: auto;
  overscroll-behavior: contain;
  background: var(--vdl-bg-panel);
  border: 1px solid var(--vdl-border-subtle);
  border-radius: var(--vdl-radius-md);
  color: var(--vdl-text-primary);
}
.output:focus-visible {
  outline: 2px solid var(--vdl-primary);
  outline-offset: 1px;
}
.output .region-state {
  height: 100%;
  min-height: 0;
}
pre {
  margin: 0;
  padding: var(--vdl-space-3);
  width: max-content;
  white-space: pre;
  font: 13px/1.7 var(--vdl-font-mono);
  user-select: text;
}
.log-status,
.tracking {
  display: flex;
  align-items: center;
  gap: var(--vdl-space-2);
}
.log-status {
  min-height: 26px;
  flex-wrap: wrap;
  font-size: 12px;
  color: var(--vdl-text-secondary);
}
.tracking::before {
  content: "";
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--vdl-success);
}
.tracking.waiting::before {
  background: var(--vdl-text-muted);
}
.count {
  margin-inline-start: auto;
}
.info {
  color: var(--vdl-info);
}
.success {
  color: var(--vdl-success);
}
.warning {
  color: var(--vdl-warning);
}
.danger,
.critical {
  color: var(--vdl-danger);
}
.critical {
  font-weight: 700;
}
.muted {
  color: var(--vdl-text-muted);
}
</style>
