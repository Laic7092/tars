import { expect, open, test } from "nsh/test";

test("streams a reply", async () => {
  let sent = "";
  const events = [
    JSON.stringify({ type: "reasoning", delta: "thinking" }),
    JSON.stringify({ type: "text", delta: "hello " }),
    JSON.stringify({ type: "text", delta: "world" }),
    JSON.stringify({ type: "done", usage: { context_tokens: 1234 } }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000000,
          }),
        "Tars.newSession": () => "s2",
        "Tars.send": (_conversation: string, text: string) => {
          sent = text;
          return "1";
        },
        "Tars.nextEvent": (_handle: string) =>
          events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": (_handle: string) => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")) && app.texts().includes("/tmp/demo"));
  await app.type("id:prompt", "hi");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().includes("hello world"));
  expect(sent).toBe("hi");
  expect(app.texts()).not.toContain("You");
  expect(app.texts()).not.toContain("Tars");
  expect(app.texts().some((text) => text.includes("0.1%/1.0M"))).toBe(true);
});

test("shows tool calls", async () => {
  const events = [
    JSON.stringify({ type: "text", delta: "checking" }),
    JSON.stringify({
      type: "tool_start",
      id: "call_1",
      name: "apply_patch",
      args: { input: "*** Begin Patch\n*** Add File: hello.txt\n+hi\n*** End Patch" },
    }),
    JSON.stringify({
      type: "tool_result",
      id: "call_1",
      name: "apply_patch",
      output: "Applied patch: added hello.txt",
      isError: false,
    }),
    JSON.stringify({ type: "text", delta: " done" }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.resume": () =>
          JSON.stringify({ session: "s1", workdir: "/tmp/demo", messages: [] }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "2",
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.type("id:prompt", "patch it");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().includes("done"));
  const order = app.texts();
  const toolIndex = order.findIndex((text) => text.includes("apply_patch"));
  expect(order.indexOf("checking")).toBeLessThan(toolIndex);
  expect(toolIndex).toBeLessThan(order.indexOf("done"));
  expect(order[toolIndex]).toContain("hello.txt");
  expect(order[toolIndex]).toContain("+1 -0");
  expect(order.some((text) => text.includes("Applied patch"))).toBe(false);
  await app.press("id:tool-apply_patch");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Applied patch")));
  expect(app.texts()).toContain("+hi");
});

test("starts a new session by default", async () => {
  let conversation = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.resume": () =>
          JSON.stringify({
            session: "s1",
            workdir: "/tmp/demo",
            messages: [{ role: "assistant", text: "old answer" }],
          }),
        "Tars.newSession": () => "s2",
        "Tars.send": (id: string) => {
          conversation = id;
          return "3";
        },
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  expect(app.texts()).not.toContain("old answer");
  await app.type("id:prompt", "new question");
  await app.keyboard.press("enter");
  await app.waitUntil(() => conversation === "s2");
});

test("resumes the last session when resumeOnStart is enabled", async () => {
  let sentSession = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            resumeOnStart: true,
          }),
        "Tars.resume": () =>
          JSON.stringify({
            session: "s-old",
            workdir: "/tmp/demo",
            messages: [
              { role: "user", text: "earlier question" },
              { role: "assistant", text: "earlier answer" },
            ],
          }),
        "Tars.newSession": () => "s-new",
        "Tars.send": (id: string) => {
          sentSession = id;
          return "12";
        },
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().includes("earlier answer"));
  await app.type("id:prompt", "follow up");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sentSession === "s-old");
});

test("auto-submits a pending continuation after resuming", async () => {
  let sent = "";
  const events = [
    JSON.stringify({ type: "text", delta: "continued after restart" }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            resumeOnStart: true,
          }),
        "Tars.resume": () =>
          JSON.stringify({
            session: "s-old",
            workdir: "/tmp/demo",
            pending: "continue the self-update",
            messages: [
              { role: "user", text: "earlier question" },
              { role: "assistant", text: "earlier answer" },
            ],
          }),
        "Tars.newSession": () => "s-new",
        "Tars.send": (_id: string, text: string) => {
          sent = text;
          return "13";
        },
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().includes("continued after restart"));
  expect(sent).toBe("continue the self-update");
  expect(app.texts().includes("earlier answer")).toBe(true);
});

test("resumes an interrupted durable turn", async () => {
  let sent = "";
  const events = [
    JSON.stringify({ type: "tool_start", id: "call_2", name: "bash", args: { command: "ls" } }),
    JSON.stringify({
      type: "tool_result",
      id: "call_2",
      name: "bash",
      output: "(interrupted by restart; tool call bash was not replayed)",
      isError: true,
    }),
    JSON.stringify({ type: "text", delta: "resumed after restart" }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            resumeOnStart: true,
          }),
        "Tars.resume": () =>
          JSON.stringify({
            session: "s-durable",
            workdir: "/tmp/demo",
            resumeStream: "77",
            messages: [
              { role: "user", text: "deploy" },
              {
                role: "tool",
                id: "call_2",
                toolName: "bash",
                toolArgs: "{\"command\":\"ls\"}",
                toolOutput: "",
                toolDone: false,
              },
            ],
          }),
        "Tars.newSession": () => "s-new",
        "Tars.send": (_id: string, text: string) => {
          sent = text;
          return "78";
        },
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().includes("resumed after restart"));
  expect(sent).toBe("");
  expect(
    app.texts().filter((text) => text.includes("bash") && text.includes("ls")).length,
  ).toBe(1);
  expect(app.texts().some((text) => text.includes("interrupted by restart"))).toBe(true);
});

test("shows durable tasks with /tasks", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s1",
        "Tars.tasks": () =>
          JSON.stringify({
            tasks: [
              { id: "t1", kind: "turn", state: "running", round: 1 },
              { id: "t2", kind: "tool_call", state: "done", toolName: "bash" },
            ],
          }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().includes("/tmp/demo"));
  await app.type("id:prompt", "/tasks");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("bash")));
  expect(app.texts().some((text) => text.includes("Assistant turn · round 1"))).toBe(true);
  expect(app.texts().some((text) => text.includes("in progress"))).toBe(true);
});

test("requests an explicit restart from a control event", async () => {
  let restarted = 0;
  const events = [
    JSON.stringify({ type: "restart", continuation: "continue after restart" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s1",
        "Tars.send": () => "9",
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.restart": () => {
          restarted += 1;
          return JSON.stringify({ restarting: true });
        },
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().includes("/tmp/demo"));
  await app.type("id:prompt", "ship it");
  await app.keyboard.press("enter");
  await app.waitUntil(() => restarted === 1);
  expect(restarted).toBe(1);
});

test("recovers an active turn after a hot reload", async () => {
  let progressCalls = 0;
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            resumeOnStart: true,
          }),
        "Tars.resume": () =>
          JSON.stringify({
            session: "s-active",
            workdir: "/tmp/demo",
            messages: [
              { role: "user", text: "run tests" },
              { role: "tool", id: "call_1", toolName: "bash", toolArgs: "{}", toolOutput: "ok" },
            ],
          }),
        "Tars.active": (id: string) => (id === "s-active" ? "42" : ""),
        "Tars.progress": (id: string) => {
          progressCalls += 1;
          const active = progressCalls < 2;
          const messages: object[] = [
            { role: "user", text: "run tests" },
            { role: "tool", id: "call_1", toolName: "bash", toolArgs: "{}", toolOutput: "ok" },
          ];
          if (!active) messages.push({ role: "assistant", text: "final answer after hot reload" });
          return JSON.stringify({
            session: id,
            active,
            contextTokens: 10,
            usage: { prompt_tokens: 5, completion_tokens: 2, cache_read_tokens: 1 },
            messages,
          });
        },
        "Tars.newSession": () => "s-new",
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("Working")));
  await app.waitUntil(() => app.texts().some((text) => text.includes("final answer after hot reload")));
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
  expect(app.texts().some((text) => text.includes("run tests"))).toBe(true);
});

test("opens a session from history", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.resume": () =>
          JSON.stringify({ session: "s1", workdir: "/tmp/demo", messages: [] }),
        "Tars.sessions": () =>
          JSON.stringify([
            { id: "s-old", title: "Earlier chat", workdir: "/tmp/old", updated: 1700000000, parent: null },
          ]),
        "Tars.open": (id: string) =>
          JSON.stringify({
            session: id,
            workdir: "/tmp/old",
            messages: [
              { role: "user", text: "question from old" },
              { role: "assistant", text: "answer from old" },
            ],
          }),
        "Tars.newSession": () => "s2",
        "Tars.fork": () => "s9",
        "Tars.send": () => "4",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/");
  await app.waitUntil(() => app.texts().some((text) => text.includes("compact")));
  expect(app.texts()).toContain("Open saved sessions");
  await app.type("id:prompt", "hi");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Earlier chat")));
  await app.press("id:session-s-old");
  await app.waitUntil(() => app.texts().includes("answer from old"));
  expect(app.texts()).toContain("question from old");
  expect(app.texts().includes("/tmp/old")).toBe(true);
  expect(app.texts().some((text) => text.includes("test-model"))).toBe(true);
});

test("forks the current session", async () => {
  let forked = "";
  let sent = "";
  const events = [
    JSON.stringify({ type: "text", delta: "existing reply" }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.fork": (id: string) => {
          forked = id;
          return "s9";
        },
        "Tars.send": (id: string) => {
          sent = id;
          return "5";
        },
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "hello");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().includes("existing reply"));
  await app.type("id:prompt", "/fork");
  await app.keyboard.press("enter");
  await app.waitUntil(() => forked === "s2");
  await app.type("id:prompt", "follow up");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sent === "s9");
});

test("ctrl+c cancels an active stream", async () => {
  let cancelled = "";
  let resolveNext: ((value: string) => void) | null = null;
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.resume": () =>
          JSON.stringify({ session: "s1", workdir: "/tmp/demo", messages: [] }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "7",
        "Tars.nextEvent": () =>
          new Promise<string>((resolve) => {
            resolveNext = resolve;
          }),
        "Tars.cancel": (id: string) => {
          cancelled = id;
          resolveNext?.(JSON.stringify({ type: "done" }));
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "long task");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Working")));
  expect(app.texts().includes("Send")).toBe(false);
  expect(app.texts().includes("Stop")).toBe(false);
  await app.keyboard.press("ctrl+c");
  await app.waitUntil(() => cancelled === "7");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
});

test("compacts with a slash command and shows context usage", async () => {
  let compacted = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000000,
          }),
        "Tars.newSession": () => "s2",
        "Tars.compact": (id: string) => {
          compacted = id;
          return JSON.stringify({
            compacted: true,
            contextTokens: 400,
            messages: [
              { role: "assistant", text: "[Conversation summary] earlier work" },
              { role: "user", text: "latest question" },
            ],
          });
        },
        "Tars.send": () => "6",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/compact");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("[Conversation summary] earlier work")));
  expect(compacted).toBe("s2");
  expect(app.texts().some((text) => text.includes("0.0%/1.0M"))).toBe(true);
  await app.type("id:prompt", "/help");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Commands:")));
});

test("navigates slash menu with arrows, tab and enter", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.sessions": () =>
          JSON.stringify([
            { id: "s-old", title: "Earlier chat", workdir: "/tmp/old", updated: 1700000000, parent: null },
          ]),
        "Tars.send": () => "8",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ new")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ history")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ fork")));
  await app.keyboard.press("up");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ history")));
  await app.keyboard.press("tab");
  await app.waitUntil(() => !app.texts().includes("▸ new") && app.texts().some((text) => text.includes("▸ history")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Earlier chat")));
});

test("navigates history with keyboard", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.sessions": () =>
          JSON.stringify([
            { id: "s-a", title: "First chat", workdir: "/tmp/a", updated: 1700000100, parent: null },
            { id: "s-b", title: "Second chat", workdir: "/tmp/b", updated: 1700000000, parent: null },
          ]),
        "Tars.open": (id: string) =>
          JSON.stringify({
            session: id,
            workdir: id === "s-b" ? "/tmp/b" : "/tmp/a",
            messages: [{ role: "assistant", text: `opened ${id}` }],
          }),
        "Tars.send": () => "9",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/history");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("First chat")));
  expect(app.texts().some((text) => text.includes("▸ First chat"))).toBe(true);
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ Second chat")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().includes("opened s-b"));
  expect(app.texts().includes("/tmp/b")).toBe(true);
  expect(app.texts().some((text) => text.includes("test-model"))).toBe(true);
  await app.type("id:prompt", "/history");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("First chat")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("First chat")));
});

test("shows thinking blocks and markdown", async () => {
  const events = [
    JSON.stringify({ type: "reasoning", delta: "thought process" }),
    JSON.stringify({
      type: "text",
      delta: "# Heading\n\n- item one\n- item two\n\n```js\nconst x = 1;\n```",
    }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "10",
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "explain");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")) && app.texts().some((text) => text.includes("Heading")));
  expect(app.texts().some((text) => text.includes("# Heading"))).toBe(false);
  expect(app.texts().some((text) => text.includes("item two"))).toBe(true);
  expect(app.texts().some((text) => text.includes("const x = 1;"))).toBe(true);
  expect(app.texts().some((text) => text.includes("Thinking (15 chars)"))).toBe(false);
  expect(app.texts().some((text) => text.includes("thought process"))).toBe(true);
});

test("shows an empty state with logo and hints", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000000,
          }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "11",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("|_   _|")));
  expect(app.texts().some((text) => text.includes("/ commands"))).toBe(true);
  expect(app.texts().some((text) => text.includes("Hi, I'm Tars"))).toBe(false);
  expect(app.texts().some((text) => text.includes("Slash commands:"))).toBe(false);
  expect(app.texts().some((text) => text.includes("Context window"))).toBe(false);
  await app.type("id:prompt", "hello");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("|_   _|")));
});

test("switches model from the picker", async () => {
  let switched = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.models": () =>
          JSON.stringify({
            current: { provider: "p1", model: "m1" },
            models: [
              { provider: "p1", model: "m1", modelName: "Model One", contextWindow: 1000, current: true },
              { provider: "p2", model: "m2", modelName: "Model Two", contextWindow: 2000, current: false },
            ],
          }),
        "Tars.setModel": (provider: string, model: string) => {
          switched = `${provider}/${model}`;
          return JSON.stringify({
            provider,
            model,
            modelName: "Model Two",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 2000,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text === "m1"));
  await app.type("id:prompt", "/model");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("p1/Model One")));
  expect(app.texts().some((text) => text.includes("p2/Model Two"))).toBe(true);
  expect(app.texts().some((text) => text.includes("▸ p1/Model One"))).toBe(true);
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ p2/Model Two")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => switched === "p2/m2");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Model: p2/Model Two")));
  expect(app.texts().some((text) => text.includes("m2"))).toBe(true);
  expect(app.texts().some((text) => text.includes("0.0%/2.0k"))).toBe(true);
});

test("runs prompt templates and skill commands", async () => {
  const sent: string[] = [];
  let expanded = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000000,
          }),
        "Tars.templates": () =>
          JSON.stringify([{ name: "review", description: "Review changes", argumentHint: "[focus]" }]),
        "Tars.skills": () =>
          JSON.stringify([
            {
              name: "pdf-tools",
              description: "PDF work",
              path: "/tmp/pdf/SKILL.md",
              disableModelInvocation: false,
            },
          ]),
        "Tars.expandTemplate": (name: string, args: string) => {
          expanded = `${name}|${args}`;
          return JSON.stringify({ name, text: `Review ${args}` });
        },
        "Tars.skill": (name: string, args: string) =>
          JSON.stringify({ name, text: `<skill name="${name}">body</skill>\n${args}` }),
        "Tars.newSession": () => "s2",
        "Tars.send": (_id: string, text: string) => {
          sent.push(text);
          return String(sent.length);
        },
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/review \"API safety\"");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sent.length === 1);
  expect(expanded).toBe('review|"API safety"');
  expect(sent[0]).toBe('Review "API safety"');
  await app.type("id:prompt", "/skill:pdf-tools extract report");
  await app.keyboard.press("enter");
  await app.waitUntil(() => sent.length === 2);
  expect(sent[1]).toContain('<skill name="pdf-tools">body</skill>');
  expect(sent[1]).toContain("extract report");
});

test("logs in and out of providers", async () => {
  let logged = "";
  let loggedOut = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.providers": () =>
          JSON.stringify([
            { provider: "p1", baseUrl: "https://one.test/v1", hasKey: true, modelCount: 2, current: true },
            { provider: "p2", baseUrl: "https://two.test/v1", hasKey: false, modelCount: 2, current: false },
          ]),
        "Tars.login": (provider: string, key: string) => {
          logged = `${provider}:${key}`;
          return JSON.stringify({ provider });
        },
        "Tars.logout": (provider: string) => {
          loggedOut = provider;
          return JSON.stringify({ provider });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text === "m1"));
  await app.type("id:prompt", "/login");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Providers (1/2)")));
  expect(app.texts().some((text) => text.includes("▸ p1"))).toBe(true);
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ p2")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Log in to p2")));
  await app.type("id:login-key", "sk-secret");
  await app.press("id:login-submit");
  await app.waitUntil(() => logged === "p2:sk-secret");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Logged in to p2")));
  await app.type("id:prompt", "/logout");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Logged in providers (1/1)")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => loggedOut === "p1");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Logged out of p1")));
});

test("switches model by name with /model argument", async () => {
  let switched = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.models": () =>
          JSON.stringify({
            current: { provider: "p1", model: "m1" },
            models: [
              { provider: "p1", model: "m1", modelName: "Model One", contextWindow: 1000, current: true },
              { provider: "p2", model: "m2", modelName: "Model Two", contextWindow: 2000, current: false },
            ],
          }),
        "Tars.setModel": (provider: string, model: string) => {
          switched = `${provider}/${model}`;
          return JSON.stringify({
            provider,
            model,
            modelName: "Model Two",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 2000,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text === "m1"));
  await app.type("id:prompt", "/model Model Two");
  await app.keyboard.press("enter");
  await app.waitUntil(() => switched === "p2/m2");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Model: p2/Model Two")));
  expect(app.texts().some((text) => text.includes("m2"))).toBe(true);
});

test("runs /stop through the slash command while a turn is active", async () => {
  let cancelled = "";
  let resolveNext: ((value: string) => void) | null = null;
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "9",
        "Tars.nextEvent": () =>
          new Promise<string>((resolve) => {
            resolveNext = resolve;
          }),
        "Tars.cancel": (id: string) => {
          cancelled = id;
          resolveNext?.(JSON.stringify({ type: "done" }));
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "long task");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Working")));
  await app.type("id:prompt", "/stop");
  await app.keyboard.press("enter");
  await app.waitUntil(() => cancelled === "9");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
});

test("runs the highlighted slash item when enter is pressed", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ new")));
  await app.keyboard.press("up");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ help")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Commands:")));
});

test("shows cache hit and cycles thinking level", async () => {
  let thinkingRequest = "";
  const events = [
    JSON.stringify({ type: "text", delta: "answer" }),
    JSON.stringify({
      type: "done",
      usage: {
        context_tokens: 100,
        cache_hit_percent: 87,
        cache_read_tokens: 87,
        session_prompt_tokens: 1000,
        session_completion_tokens: 250,
        session_cache_read_tokens: 870,
      },
    }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            modelName: "Test Model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
            reasoning: true,
            thinkingLevel: "high",
            thinkingLevels: ["low", "high", "max"],
          }),
        "Tars.setThinkingLevel": (level: string) => {
          thinkingRequest = level;
          return JSON.stringify({
            provider: "test",
            model: "test-model",
            modelName: "Test Model",
            workdir: "/tmp/demo",
            contextWindow: 1000,
            reasoning: true,
            thinkingLevel: level,
            thinkingLevels: ["low", "high", "max"],
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("• high")));
  await app.type("id:prompt", "hi");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("CH87.0%")));
  expect(app.texts().some((text) => text.includes("↑1.0k"))).toBe(true);
  expect(app.texts().some((text) => text.includes("↓250"))).toBe(true);
  expect(app.texts().some((text) => text.includes("R870"))).toBe(true);
  expect(app.texts().some((text) => text.includes("• high"))).toBe(true);
  await app.type("id:prompt", "/thinking");
  await app.keyboard.press("enter");
  await app.waitUntil(() => thinkingRequest === "max");
  await app.waitUntil(() => app.texts().some((text) => text.includes("• max")));
  expect(app.texts().some((text) => text.includes("Thinking: max"))).toBe(true);
});

test("switches theme from the picker and by name", async () => {
  let savedTheme = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            workdir: "/tmp/demo",
            theme: "black",
          }),
        "Tars.resume": () =>
          JSON.stringify({ session: "s1", workdir: "/tmp/demo", messages: [], usage: {} }),
        "Tars.newSession": () => "s2",
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.setTheme": (theme: string) => {
          savedTheme = theme;
          return JSON.stringify({ provider: "test", model: "test-model", workdir: "/tmp/demo", theme });
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/theme");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ Black")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ White")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => savedTheme === "white");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Theme: White")));
  await app.type("id:prompt", "/theme black");
  await app.keyboard.press("enter");
  await app.waitUntil(() => savedTheme === "black");
  expect(app.texts().some((text) => text.includes("Theme: Black"))).toBe(true);
});

test("switches model from the picker while a turn is active", async () => {
  let switched = "";
  let resolveNext: ((value: string) => void) | null = null;
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.models": () =>
          JSON.stringify({
            current: { provider: "p1", model: "m1" },
            models: [
              { provider: "p1", model: "m1", modelName: "Model One", contextWindow: 1000, current: true },
              { provider: "p2", model: "m2", modelName: "Model Two", contextWindow: 2000, current: false },
            ],
          }),
        "Tars.setModel": (provider: string, model: string) => {
          switched = `${provider}/${model}`;
          return JSON.stringify({
            provider,
            model,
            modelName: "Model Two",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 2000,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "9",
        "Tars.nextEvent": () =>
          new Promise<string>((resolve) => {
            resolveNext = resolve;
          }),
        "Tars.cancel": () => {
          resolveNext?.(JSON.stringify({ type: "done" }));
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("m1")));
  await app.type("id:prompt", "long task");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Working")));
  await app.type("id:prompt", "/model");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Models (1/2)")));
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitUntil(() => switched === "p2/m2");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Model: p2/Model Two")));
  expect(app.texts().some((text) => text.includes("Working"))).toBe(true);
  await app.type("id:prompt", "/stop");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
});

test("offers theme options directly in the slash menu", async () => {
  let savedTheme = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            workdir: "/tmp/demo",
            theme: "sys",
          }),
        "Tars.newSession": () => "s2",
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.setTheme": (theme: string) => {
          savedTheme = theme;
          return JSON.stringify({ provider: "test", model: "test-model", workdir: "/tmp/demo", theme });
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/theme");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ theme")));
  expect(app.texts().some((text) => text.includes("Black"))).toBe(true);
  expect(app.texts().some((text) => text.includes("White"))).toBe(true);
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ black")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ white")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => savedTheme === "white");
  expect(app.texts().some((text) => text.includes("Theme: White"))).toBe(true);
  await app.type("id:prompt", "/theme bl");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ black")));
  expect(app.texts().some((text) => text.includes("white"))).toBe(false);
  await app.keyboard.press("enter");
  await app.waitUntil(() => savedTheme === "black");
});

test("follows the system appearance with the sys theme", async () => {
  const app = await open("./App.tsx", {
    colorScheme: "dark",
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            workdir: "/tmp/demo",
            theme: "sys",
          }),
        "Tars.newSession": () => "s2",
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.setTheme": (theme: string) =>
          JSON.stringify({ provider: "test", model: "test-model", workdir: "/tmp/demo", theme }),
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  expect(app.viewStyle("id:input-bar")?.backgroundColor).toBe("#282c34ff");
  await app.setColorScheme("light");
  await app.waitUntil(() => app.viewStyle("id:input-bar")?.backgroundColor === "#f7f6f6ff");
  await app.type("id:prompt", "/theme black");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.viewStyle("id:input-bar")?.backgroundColor === "#282c34ff");
  await app.setColorScheme("light");
  expect(app.viewStyle("id:input-bar")?.backgroundColor).toBe("#282c34ff");
});

test("offers tarsfs subcommands in the slash menu", async () => {
  const calls: string[] = [];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            workdir: "/tmp/demo",
            storage: "local",
          }),
        "Tars.newSession": () => "s2",
        "Tars.tarsfs": (_id: string, command: string) => {
          calls.push(command);
          return JSON.stringify({ storage: "tarsfs", action: command });
        },
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/tarsfs");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ tarsfs")));
  expect(app.texts().some((text) => text.includes("status"))).toBe(true);
  expect(app.texts().some((text) => text.includes("publish"))).toBe(true);
  await app.type("id:prompt", " ");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ status")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ diff")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => calls.length === 1);
  expect(calls[0]).toBe("diff");
  expect(app.texts().some((text) => text.includes('"action":"diff"'))).toBe(true);
});

test("offers model options directly in the slash menu", async () => {
  let switched = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.models": () =>
          JSON.stringify({
            current: { provider: "p1", model: "m1" },
            models: [
              { provider: "p1", model: "m1", modelName: "Model One", contextWindow: 1000, current: true },
              { provider: "p2", model: "m2", modelName: "Model Two", contextWindow: 2000, current: false },
            ],
          }),
        "Tars.setModel": (provider: string, model: string) => {
          switched = `${provider}/${model}`;
          return JSON.stringify({
            provider,
            model,
            modelName: "Model Two",
            workdir: "/tmp/demo",
            contextWindow: 2000,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text === "m1"));
  await app.type("id:prompt", "/model");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ model")));
  await app.waitUntil(() => app.texts().some((text) => text.includes("p2/m2")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ p1/m1")));
  await app.keyboard.press("down");
  await app.waitUntil(() => app.texts().some((text) => text.includes("▸ p2/m2")));
  await app.keyboard.press("enter");
  await app.waitUntil(() => switched === "p2/m2");
  expect(app.texts().some((text) => text.includes("Model: p2/Model Two"))).toBe(true);
});

test("follows streaming output to the bottom", async () => {
  const lines =
    Array.from({ length: 200 }, (_, index) => `stream line ${index + 1}`).join("\n") +
    "\nstream-tail-marker";
  const events = [
    JSON.stringify({ type: "text", delta: lines }),
    JSON.stringify({ type: "done" }),
  ];
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "14",
        "Tars.nextEvent": () => events.shift() ?? JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  const distanceFromBottom = () => {
    const content = app.layout("id:chat-content");
    const viewport = app.layout("id:chat-scroll");
    if (!content || !viewport || viewport.height <= 0) return Number.POSITIVE_INFINITY;
    return content.y + content.height - (viewport.y + viewport.height);
  };
  const atBottom = () => {
    const content = app.layout("id:chat-content");
    const viewport = app.layout("id:chat-scroll");
    if (!content || !viewport || viewport.height <= 0) return false;
    return content.height > viewport.height && distanceFromBottom() <= 2;
  };
  await app.type("id:prompt", "print a lot");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("stream-tail-marker")));
  await app.waitUntil(atBottom);
});

test("stops following after scrolling up and follows again at the bottom", async () => {
  const queue: string[] = [];
  let waiting: ((value: string) => void) | null = null;
  const push = (event: object) => {
    const raw = JSON.stringify(event);
    if (waiting) {
      const resolve = waiting;
      waiting = null;
      resolve(raw);
    } else {
      queue.push(raw);
    }
  };
  const lines =
    Array.from({ length: 200 }, (_, index) => `stream line ${index + 1}`).join("\n") +
    "\nfirst-tail-marker";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({ provider: "test", model: "test-model", baseUrl: "", workdir: "/tmp/demo" }),
        "Tars.newSession": () => "s2",
        "Tars.send": () => "15",
        "Tars.nextEvent": () => {
          if (queue.length > 0) return queue.shift()!;
          return new Promise<string>((resolve) => {
            waiting = resolve;
          });
        },
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  const distanceFromBottom = () => {
    const content = app.layout("id:chat-content");
    const viewport = app.layout("id:chat-scroll");
    if (!content || !viewport || viewport.height <= 0) return Number.POSITIVE_INFINITY;
    return content.y + content.height - (viewport.y + viewport.height);
  };
  const atBottom = () => {
    const content = app.layout("id:chat-content");
    const viewport = app.layout("id:chat-scroll");
    if (!content || !viewport || viewport.height <= 0) return false;
    return content.height > viewport.height && distanceFromBottom() <= 2;
  };
  await app.type("id:prompt", "print a lot");
  await app.keyboard.press("enter");
  push({ type: "text", delta: lines });
  await app.waitUntil(atBottom);
  await app.scroll("id:chat-scroll", -300);
  await app.waitUntil(() => distanceFromBottom() >= 250);
  push({ type: "text", delta: "\nsecond-tail-marker" });
  await app.waitUntil(() => app.texts().some((text) => text.includes("second-tail-marker")));
  expect(distanceFromBottom()).toBeGreaterThan(250);
  await app.scroll("id:chat-scroll", 5000);
  await app.waitUntil(atBottom);
  push({ type: "text", delta: "\nthird-tail-marker" });
  await app.waitUntil(() => app.texts().some((text) => text.includes("third-tail-marker")));
  await app.waitUntil(atBottom);
  push({ type: "done" });
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Working")));
});

test("filters models with the picker search field", async () => {
  let switched = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.models": () =>
          JSON.stringify({
            current: { provider: "p1", model: "m1" },
            models: [
              { provider: "p1", model: "m1", modelName: "Model One", contextWindow: 1000, current: true },
              { provider: "p2", model: "m2", modelName: "Model Two", contextWindow: 2000, current: false },
              { provider: "p3", model: "m3", modelName: "Model Three", contextWindow: 3000, current: false },
            ],
          }),
        "Tars.setModel": (provider: string, model: string) => {
          switched = `${provider}/${model}`;
          return JSON.stringify({
            provider,
            model,
            modelName: model === "m2" ? "Model Two" : "Model",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 2000,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("m1")));
  await app.type("id:prompt", "/model");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Models (1/3)")));
  await app.keyboard.press("t");
  await app.keyboard.press("w");
  await app.keyboard.press("o");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Models (1/3)")));
  expect(app.texts().some((text) => text.includes("p1/Model One"))).toBe(false);
  expect(app.texts().some((text) => text.includes("p2/Model Two"))).toBe(true);
  await app.keyboard.press("enter");
  await app.waitUntil(() => switched === "p2/m2");
  expect(app.texts().some((text) => text.includes("Model: p2/Model Two"))).toBe(true);
});

test("filters providers with the picker search field", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "p1",
            model: "m1",
            modelName: "Model One",
            baseUrl: "",
            workdir: "/tmp/demo",
            contextWindow: 1000,
          }),
        "Tars.providers": () =>
          JSON.stringify([
            { provider: "p1", baseUrl: "https://one.test/v1", hasKey: true, modelCount: 2, current: true },
            { provider: "p2", baseUrl: "https://two.test/v1", hasKey: false, modelCount: 2, current: false },
            { provider: "p3", baseUrl: "https://three.test/v1", hasKey: false, modelCount: 2, current: false },
          ]),
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("m1")));
  await app.type("id:prompt", "/login");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Providers (1/3)")));
  await app.keyboard.press("t");
  await app.keyboard.press("w");
  await app.keyboard.press("o");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Providers (1/3)")));
  expect(app.texts().some((text) => text.includes("▸ p2"))).toBe(true);
  expect(app.texts().some((text) => text.includes("p1"))).toBe(false);
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Log in to p2")));
});

test("filters history and themes through the shared picker", async () => {
  let savedTheme = "";
  const app = await open("./App.tsx", {
    modules: {
      "tars-native": {
        "Tars.info": () =>
          JSON.stringify({
            provider: "test",
            model: "test-model",
            baseUrl: "",
            workdir: "/tmp/demo",
            theme: "sys",
          }),
        "Tars.sessions": () =>
          JSON.stringify([
            { id: "s-a", title: "First chat", workdir: "/tmp/a", updated: 1700000100, parent: null },
            { id: "s-b", title: "Second chat", workdir: "/tmp/b", updated: 1700000000, parent: null },
          ]),
        "Tars.setTheme": (theme: string) => {
          savedTheme = theme;
          return JSON.stringify({
            provider: "test",
            model: "test-model",
            workdir: "/tmp/demo",
            theme,
          });
        },
        "Tars.templates": () => "[]",
        "Tars.skills": () => "[]",
        "Tars.newSession": () => "s2",
        "Tars.send": () => "1",
        "Tars.nextEvent": () => JSON.stringify({ type: "done" }),
        "Tars.cancel": () => {},
      },
    },
  });
  await app.waitUntil(() => app.texts().some((text) => text.includes("test-model")));
  await app.type("id:prompt", "/history");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("First chat")));
  await app.keyboard.press("s");
  await app.keyboard.press("e");
  await app.keyboard.press("c");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Sessions (1/2)")));
  expect(app.texts().some((text) => text.includes("First chat"))).toBe(false);
  expect(app.texts().some((text) => text.includes("▸ Second chat"))).toBe(true);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("Second chat")));
  await app.type("id:prompt", "/theme");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Themes (3/3)")));
  await app.keyboard.press("w");
  await app.keyboard.press("h");
  await app.keyboard.press("i");
  await app.waitUntil(() => app.texts().some((text) => text.includes("Themes (1/3)")));
  expect(app.texts().some((text) => text.includes("▸ White"))).toBe(true);
  await app.keyboard.press("enter");
  await app.waitUntil(() => savedTheme === "white");
  expect(app.texts().some((text) => text.includes("Theme: White"))).toBe(true);
});
