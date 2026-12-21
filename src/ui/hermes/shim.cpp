// A C ABI over Hermes's JSI for superb::ui: make a runtime, give JS
// host functions (__superbCommit for reconciler ops, __superbLog for console
// output, __superbSend for bridge commands, __superbTake for what the host
// queued, __superbFrame to ask for an animation frame), evaluate a bundle
// (source, or bytecode from hermesc: Hermes tells them apart), call into it,
// drain microtasks.

#include <hermes/hermes.h>
#include <jsi/jsi.h>

#include <cstring>
#include <memory>
#include <string>

using namespace facebook;

extern "C" {
typedef void (*superb_text_fn)(void *user, const char *text, size_t len);
typedef const char *(*superb_query_fn)(void *user);

struct SuperbHermes {
  std::unique_ptr<jsi::Runtime> rt;
  superb_text_fn commit;
  superb_text_fn log;
  superb_text_fn send;
  superb_query_fn take;
  superb_text_fn frame;
  void *user;
  std::string error;
};

static void host(SuperbHermes *h, const char *name, superb_text_fn fn) {
  jsi::Runtime &rt = *h->rt;
  auto f = jsi::Function::createFromHostFunction(
      rt, jsi::PropNameID::forAscii(rt, name), 1,
      [h, fn](jsi::Runtime &rt, const jsi::Value &, const jsi::Value *args,
              size_t n) -> jsi::Value {
        std::string s;
        if (n > 0) {
          s = args[0].isString() ? args[0].getString(rt).utf8(rt)
                                 : args[0].toString(rt).utf8(rt);
        }
        fn(h->user, s.data(), s.size());
        return jsi::Value::undefined();
      });
  rt.global().setProperty(rt, name, f);
}

SuperbHermes *superb_hermes_new(superb_text_fn commit, superb_text_fn log,
                                superb_text_fn send, superb_query_fn take,
                                superb_text_fn frame, void *user) {
  auto config = ::hermes::vm::RuntimeConfig::Builder()
                    .withMicrotaskQueue(true)
                    // Bundlers emit per-iteration let closures and classes.
                    .withEnableBlockScoping(true)
                    .withES6Class(true)
                    // Lazy compilation of a large bundle with block scoping crashes
                    // in JSParserImpl::parseLazyFunction; compile it once, up front.
                    .withCompilationMode(::hermes::vm::ForceEagerCompilation)
                    .build();
  auto *h = new SuperbHermes{facebook::hermes::makeHermesRuntime(config),
                             commit, log, send, take, frame, user, {}};
  host(h, "__superbCommit", commit);
  host(h, "__superbLog", log);
  host(h, "__superbSend", send);
  host(h, "__superbFrame", frame);
  auto takeFn = jsi::Function::createFromHostFunction(
      *h->rt, jsi::PropNameID::forAscii(*h->rt, "__superbTake"), 0,
      [h](jsi::Runtime &rt, const jsi::Value &, const jsi::Value *,
          size_t) -> jsi::Value {
        const char *s = h->take(h->user);
        return jsi::String::createFromUtf8(
            rt, reinterpret_cast<const uint8_t *>(s), std::strlen(s));
      });
  h->rt->global().setProperty(*h->rt, "__superbTake", takeFn);
  return h;
}

static int guard(SuperbHermes *h, const std::function<void()> &f) {
  try {
    f();
    return 0;
  } catch (const jsi::JSError &e) {
    h->error = e.getMessage() + "\n" + e.getStack();
  } catch (const std::exception &e) {
    h->error = e.what();
  }
  return 1;
}

int superb_hermes_eval(SuperbHermes *h, const char *src, size_t len,
                       const char *url) {
  return guard(h, [&] {
    h->rt->evaluateJavaScript(
        std::make_shared<jsi::StringBuffer>(std::string(src, len)), url);
    h->rt->drainMicrotasks();
  });
}

int superb_hermes_call(SuperbHermes *h, const char *name, const char *arg,
                       size_t len) {
  return guard(h, [&] {
    jsi::Runtime &rt = *h->rt;
    auto f = rt.global().getPropertyAsFunction(rt, name);
    f.call(rt, jsi::String::createFromUtf8(
                   rt, reinterpret_cast<const uint8_t *>(arg), len));
    rt.drainMicrotasks();
  });
}

const char *superb_hermes_error(SuperbHermes *h) { return h->error.c_str(); }

void superb_hermes_free(SuperbHermes *h) { delete h; }
}
