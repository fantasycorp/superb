import { describe, expect, test } from "bun:test";
import { dispatch, TextInput, type NativeEvent, type Op } from "../src";
import { createRoot } from "../src/daw";

function mountInput(props: Parameters<typeof TextInput>[0]) {
  const ops: Op[] = [];
  const root = createRoot((batch) => ops.push(...batch));
  root.render(<TextInput {...props} />);
  const inputBox = ops.find((o) => o.op === "create" && o.props?.role === "textbox") as Extract<Op, { op: "create" }>;
  const id = inputBox.id;
  const box = { id, x: 0, y: 0, w: 200, h: 28 };
  const mods0 = { shift: false, ctrl: false, alt: false, meta: false };
  const send = (ev: Partial<NativeEvent> & { type: NativeEvent["type"] }) =>
    dispatch([{ path: [box], x: 10, y: 14, repeat: false, mods: mods0, ...ev }]);
  const key = (k: string, mods?: Partial<typeof mods0>) =>
    send({ type: "keydown", key: k, code: k, mods: { ...mods0, ...mods } });
  const latestText = () => {
    let txt = "";
    let props: any = {};
    for (const o of ops) {
      if (o.op === "create" && o.kind === "text") {
        txt = o.text ?? "";
        props = o.props ?? {};
      } else if (o.op === "text") {
        txt = o.text;
      } else if (o.op === "props" && (o.props.caret !== undefined || o.props.selection !== undefined || o.props.preedit !== undefined)) {
        props = o.props;
      }
    }
    return { text: txt, props };
  };
  return { root, send, key, latestText, id };
}

describe("TextInput full editing, selection, clipboard, and IME", () => {
  test("caret navigation, Shift+Arrow selection, Cmd/Ctrl+A, and replacement", () => {
    let value = "hello world";
    const m = mountInput({ defaultValue: value, onChangeText: (v) => { value = v; } });
    m.send({ type: "focus" });

    // Move left 5 chars ("world") with Shift held -> selects "world"
    for (let i = 0; i < 5; i++) m.key("ArrowLeft", { shift: true });
    expect(m.latestText().props.selection).toEqual([6, 11]);

    // Typing replaces selection
    m.key("!");
    expect(value).toBe("hello !");

    // Cmd/Ctrl+A selects all, Backspace clears
    m.key("a", { meta: true });
    expect(m.latestText().props.selection).toEqual([0, 7]);
    m.key("Backspace");
    expect(value).toBe("");
    m.root.unmount();
  });

  test("clipboard copy, cut, and paste", () => {
    let value = "Bass Line";
    const m = mountInput({ defaultValue: value, onChangeText: (v) => { value = v; } });
    m.send({ type: "focus" });
    m.key("a", { ctrl: true });
    m.key("c", { ctrl: true });
    m.key("ArrowRight");
    m.send({ type: "paste", text: " 2" });
    expect(value).toBe("Bass Line 2");

    // Cut all then paste back via Cmd+V fallback clipboard
    m.key("a", { meta: true });
    m.key("x", { meta: true });
    expect(value).toBe("");
    m.key("v", { meta: true });
    expect(value).toBe("Bass Line 2");
    m.root.unmount();
  });

  test("IME composition preedit and commit + accessibility setvalue", () => {
    let value = "hi ";
    const m = mountInput({ defaultValue: value, onChangeText: (v) => { value = v; } });
    m.send({ type: "focus" });
    m.send({ type: "compositionstart" });
    m.send({ type: "compositionupdate", text: "にほん" });
    expect(m.latestText().text).toBe("hi にほん");
    expect(m.latestText().props.preedit).toBe("にほん");

    m.send({ type: "compositionend", text: "日本" });
    expect(value).toBe("hi 日本");
    expect(m.latestText().props.preedit).toBeUndefined();

    // Accessibility SetValue replaces full text
    m.send({ type: "setvalue", text: "Lead Synth" });
    expect(value).toBe("Lead Synth");
    m.root.unmount();
  });
});
