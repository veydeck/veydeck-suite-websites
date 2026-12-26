/** 由主控统一展示操作反馈，独立打开时保留可随语言切换的本地通知。 */
import { computed, shallowRef } from "vue";
import type { ToastItem } from "@veydeck/vue";
import { bridge } from "./bridge";
import { errorMessage, t } from "./i18n";

const current = shallowRef<{
  id: string;
  type: ToastItem["type"];
  value: unknown;
}>();
let sequence = 0;
let timer: number | undefined;

const notificationDuration = 5000;

/** 写入已生效后的刷新警告需要与提交失败明确区分。 */
function notificationTitle(type: ToastItem["type"]) {
  if (type === "success") return t("操作成功");
  if (type === "warning") return t("刷新失败");
  return t("操作失败");
}

export const toasts = computed<ToastItem[]>(() => {
  const item = current.value;
  if (!item) return [];
  return [
    {
      id: item.id,
      type: item.type,
      title: notificationTitle(item.type),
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

/** 通知发往主控后不再创建本地 Toast 和定时器。 */
export function notify(value: unknown, type: ToastItem["type"] = "error") {
  closeToast();
  if (
    bridge.notify({
      type,
      title: `${t("网站管理")} · ${notificationTitle(type)}`,
      message: errorMessage(value),
      duration: notificationDuration,
    })
  )
    return;
  const id = String(++sequence);
  current.value = { id, type, value };
  timer = window.setTimeout(() => closeToast(id), notificationDuration);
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
