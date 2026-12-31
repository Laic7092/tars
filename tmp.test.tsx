import { open, test } from "nsh/test";
test("probe", async () => {
  let resolveNext: ((value: string) => void) | null = null;
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () => JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "9",
        "Tars.nextEvent": () => new Promise<string>((resolve) => { resolveNext = resolve; }),
        "Tars.cancel": () => resolveNext?.(JSON.stringify({ type: "done" })),
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "long task");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Working")));
  console.log("PROBE", JSON.stringify({ input: app.layout("id:input-bar"), badge: app.layout("id:working-badge"), prompt: app.layout("id:prompt"), badgeStyle: app.viewStyle("id:working-badge"), inputStyle: app.viewStyle("id:input-bar") }));
  await app.screenshot("/home/laix/tars/tmp.png");
  await app.type("id:prompt", "/stop");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
});
