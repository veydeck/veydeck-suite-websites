/** 在当前套件窗口统一显示操作反馈，语言变化时重新翻译原始消息。 */
import { computed, shallowRef } from "vue";
import type { ToastItem } from "@veydeck/vue";
import { errorMessage, t } from "./i18n";

const current = shallowRef<{
  id: string;
  type: ToastItem["type"];
  value: unknown;
}>();
let sequence = 0;
let timer: number | undefined;

export const toasts = computed<ToastItem[]>(() => {
  const item = current.value;
  if (!item) return [];
  const title =
    item.type === "success"
      ? "操作成功"
      : item.type === "warning"
        ? "刷新失败"
        : "操作失败";
  return [
    {
      id: item.id,
      type: item.type,
      title: t(title),
      message: errorMessage(item.value),
    },
  ];
});

/** 旧通知的关闭动画或定时器不能清除后来的操作结果。 */
export function closeToast(id?: string) {
  if (id && current.value?.id !== id) return;
  window.clearTimeout(timer);
  current.value = undefined;
}

/** 同一窗口展示最近一次操作的结果，避免重复通知遮挡操作。 */
export function notify(value: unknown, type: ToastItem["type"] = "error") {
  closeToast();
  const id = String(++sequence);
  current.value = { id, type, value };
  timer = window.setTimeout(() => closeToast(id), 5000);
}

/** 写入已成功时，后续读取失败只提示刷新，不引导用户重复提交。 */
export async function afterChange(
  message: string,
  refresh: () => Promise<void>,
) {
  try {
    await refresh();
    notify(message, "success");
  } catch {
    notify("操作已生效，列表刷新失败，请手动刷新。", "warning");
  }
}
