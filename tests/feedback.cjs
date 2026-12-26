/** 模拟服务端读写分离的失败场景，验证刷新不会清空内容或改变布局。 */
const {
  chromium,
  expect,
} = require("../frontend/node_modules/@playwright/test");
const path = require("node:path");

/** 所有请求均在浏览器中拦截，不访问真实管理服务。 */
async function check(browser, width, height, colorScheme) {
  const page = await browser.newPage({
    locale: "zh-CN",
    viewport: { width, height },
    colorScheme,
  });
  page.setDefaultTimeout(4000);
  let reads = 0,
    logReads = 0;
  const initial = Promise.withResolvers();
  const site = {
    id: "example",
    name: "demo".repeat(45),
    revision: 1,
    directory: "demo",
    domains: ["demo.example"],
    kind: "static",
    port: 80,
    enabled: true,
    runDir: ".",
  };
  const failure = { status: 503, json: { error: "模拟读取失败" } };
  await page.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== "https://suite.test") return route.abort();
    const uri = url.pathname;
    if (uri === "/api/state") {
      if (++reads === 1) await initial.promise;
      if (reads !== 2) return route.fulfill(failure);
      return route.fulfill({
        json: { sites: [site], certificates: [], hostDataDir: "/demo" },
      });
    }
    if (uri === "/api/sites/example" && route.request().method() === "PUT") {
      return route.fulfill({
        json: { ...route.request().postDataJSON(), revision: 2 },
      });
    }
    if (uri === "/api/logs") {
      logReads++;
      const limit = Number(url.searchParams.get("limit"));
      const cursor = url.searchParams.get("cursor");
      if (logReads === 2 || logReads === 3) return route.fulfill(failure);
      const lines = cursor ? [`new line ${logReads}`] : Array.from({length:limit}, (_, i) => "line " + i);
      return route.fulfill({json:{lines, cursor:String(logReads), reset: !cursor}});
    }
    if (uri.startsWith("/api/")) return route.abort();
    return route.fulfill({
      path: path.join(
        __dirname,
        "../frontend/dist",
        uri === "/" ? "index.html" : uri,
      ),
    });
  });
  await page.goto("https://suite.test/");
  const ui = (name) => page.locator('[data-ui="' + name + '"]');
  await expect(page.getByRole("status")).toContainText("加载中");
  await expect(ui("sites-table")).toHaveCount(0);
  initial.resolve();
  await ui("retry-state").click();
  const table = ui("sites-table"),
    toast = page.locator(".vl-toast-container");
  await expect(table.locator("tbody .log-value")).toHaveAttribute(
    "title",
    site.name,
  );
  const heightBefore = await table.evaluate((el) => el.clientHeight);
  await ui("table-site-directory").click();
  await expect(toast).toContainText("请从 Veydeck");
  await ui("delete-site").click();
  await expect(page.getByRole("dialog")).not.toContainText("请从 Veydeck");
  await page.keyboard.press("Escape");
  await expect(table).toHaveJSProperty("clientHeight", heightBefore);

  // 从遮罩边缘实际点击，确保新建保留草稿、已有站点仍能按原方式关闭。
  const overlay = ui("site-dialog");
  const name = page.getByLabel("名称", { exact: true });
  await ui("create-site").click();
  await name.fill("未提交的网站");
  await ui("site-domains").fill("pending.example");
  await overlay.click({ position: { x: 4, y: 4 } });
  await expect(name).toHaveValue("未提交的网站");
  await expect(ui("site-domains")).toHaveValue("pending.example");
  await overlay.getByRole("button", { name: "关闭", exact: true }).last().click();
  await expect(overlay).toBeHidden();
  await expect(ui("create-site")).toBeFocused();
  await ui("create-site").click();
  await overlay.locator(".vl-dialog-close-btn").click();
  await expect(overlay).toBeHidden();
  await ui("edit-site").click();
  await overlay.click({ position: { x: 4, y: 4 } });
  await expect(overlay).toBeHidden();

  await ui("edit-site").click();
  await ui("site-domains").fill("");
  await ui("save-site").click();
  await expect(ui("site-domains")).toBeFocused();
  await ui("site-domains").fill("demo.example");
  await name.fill("保存的名称");
  await ui("save-site").click();
  await expect(toast).toContainText("操作已生效");
  await name.fill("未保存的草稿");
  await page.keyboard.press("Escape");
  await expect(table).toContainText("保存的名称");
  await expect(table).not.toContainText("未保存的草稿");

  // 用浏览器虚拟时钟验证两秒追踪、连续失败去重、阅读快照与暂停补取。
  await page.clock.install();
  await ui("workspace-menu").getByRole("button", { name: "Nginx 日志", exact: true }).click();
  const output = ui("log-output");
  const rows = output.locator('[data-slot="log-line"]');
  await expect(rows).toHaveCount(100);
  await expect(rows.last()).toHaveText("line 99");
  await expect.poll(() => output.evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight)).toBeLessThan(2);
  await output.evaluate(el => (el.scrollTop = 200));
  await expect(ui("log-latest")).toBeVisible();
  await page.clock.fastForward(2050);
  await expect(toast).toContainText("模拟读取失败");
  await expect(ui("log-status")).toContainText("正在重连");
  await toast.locator(".vl-toast-close").click();
  await page.clock.fastForward(2050);
  await expect.poll(() => logReads).toBe(3);
  await expect(toast).not.toContainText("模拟读取失败");
  await page.clock.fastForward(2050);
  await expect(ui("log-latest")).toContainText("有 1 条新日志");
  await expect(output).toHaveJSProperty("scrollTop", 200);
  await expect(rows.last()).toHaveText("line 99");
  await ui("log-latest").click();
  await expect(rows.last()).toHaveText("new line 4");
  await expect(rows).toHaveCount(100);
  await ui("log-follow").click();
  await page.clock.fastForward(5000);
  await expect.poll(() => logReads).toBe(4);
  await ui("log-follow").click();
  await expect(rows.last()).toHaveText("new line 5");
  const search = page.getByRole("textbox",{name:"搜索日志"});
  await search.fill("NEW LINE");
  await expect(rows).toHaveCount(2);
  await search.fill("missing");
  await expect(ui("empty-log")).toContainText("没有匹配的日志");
  await search.clear();
  await ui("log-limit").click();
  await page.getByRole("option", {name:"最近 1,000 条",exact:true}).click();
  await expect(rows).toHaveCount(1000);
  await ui("workspace-menu").getByRole("button", {name:"网站列表",exact:true}).click();
  await page.clock.fastForward(5000);
  await expect.poll(() => logReads).toBe(6);
  await page.close();
}

(async () => {
  const browser = await chromium.launch();
  try {
    for (const theme of ["light", "dark"]) {
      await check(browser, 960, 610, theme);
      await check(browser, 1280, 770, theme);
    }
    console.log(
      "PASS: 首次重试、新建网站防误关、弹窗隔离、保存后刷新失败、长文本、日志增量追踪、暂停、搜索和滚动位置",
    );
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
