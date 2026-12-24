/** 网站套件 Vue 入口。 */
import { createApp, h } from "vue";
import "@veydeck/tokens";
import "@veydeck/vue/style.css";
import "./style.css";
import App from "./App.vue";
import { VeyLocaleProvider } from "@veydeck/vue";
import { locale } from "./bridge";

/** 让分页读屏文案等组件内置消息随套件语言切换，保留业务组件实例。 */
createApp({
  setup: () => () =>
    h(VeyLocaleProvider, { locale: locale.value }, () => h(App)),
}).mount("#app");
