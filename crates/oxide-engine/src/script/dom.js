// The DOM, events and timers, built from the few operations the engine gives.
// Written in the part of JavaScript that Oxide Script runs: no classes or
// destructuring.
(function (host, compile) {
"use strict";

var global = globalThis;

function accessor(on, name, get, set) {
  Object.defineProperty(on, name, { get: get, set: set, enumerable: true, configurable: true });
}
function hidden(on, name, value) {
  Object.defineProperty(on, name, { value: value, writable: true, configurable: true });
}
function methods(on, list) {
  Object.keys(list).forEach(function (name) { hidden(on, name, list[name]); });
}
function illegal() { throw new TypeError("Illegal constructor"); }

// ---- Nodes and the objects scripts see them as ----

function EventTarget() { illegal(); }
function Node() { illegal(); }
function Element() { illegal(); }
function HTMLElement() { illegal(); }
function CharacterData() { illegal(); }
function Text() { illegal(); }
function Comment() { illegal(); }
function Document() { illegal(); }
[[Node, EventTarget], [Element, Node], [HTMLElement, Element], [CharacterData, Node],
 [Text, CharacterData], [Comment, CharacterData], [Document, Node]].forEach(function (pair) {
  Object.setPrototypeOf(pair[0].prototype, pair[1].prototype);
});

var wrappers = Object.create(null);

function wrap(number) {
  if (number === null || number === undefined) return null;
  var node = wrappers[number];
  if (node) return node;
  var type = host("type", number);
  var kind = type === 1 ? HTMLElement : type === 3 ? Text : type === 8 ? Comment
    : type === 9 ? Document : Node;
  node = Object.create(kind.prototype);
  Object.defineProperty(node, "__node", { value: number });
  wrappers[number] = node;
  return node;
}
function wrapAll(list) { return list.map(wrap); }
function handle(node) {
  if (node && typeof node.__node === "number") return node.__node;
  throw new TypeError("a node was expected");
}
// What `append` and its like are given: nodes, or text to make nodes of.
function handles(things) {
  return things.map(function (thing) {
    return thing && typeof thing.__node === "number" ? thing.__node : host("createText", String(thing));
  });
}

function sibling(node, forward, elements) {
  return wrap(host("sibling", handle(node), forward, elements));
}

var readers = {
  nodeType: function () { return host("type", handle(this)); },
  nodeName: function () {
    var type = this.nodeType;
    return type === 1 ? this.tagName : type === 3 ? "#text" : type === 8 ? "#comment" : "#document";
  },
  parentNode: function () { return wrap(host("parent", handle(this))); },
  parentElement: function () {
    var parent = this.parentNode;
    return parent && parent.nodeType === 1 ? parent : null;
  },
  childNodes: function () { return wrapAll(host("children", handle(this), false)); },
  children: function () { return wrapAll(host("children", handle(this), true)); },
  childElementCount: function () { return host("children", handle(this), true).length; },
  firstChild: function () { return this.childNodes[0] || null; },
  lastChild: function () { var all = this.childNodes; return all[all.length - 1] || null; },
  firstElementChild: function () { return this.children[0] || null; },
  lastElementChild: function () { var all = this.children; return all[all.length - 1] || null; },
  nextSibling: function () { return sibling(this, true, false); },
  previousSibling: function () { return sibling(this, false, false); },
  nextElementSibling: function () { return sibling(this, true, true); },
  previousElementSibling: function () { return sibling(this, false, true); },
  isConnected: function () {
    var root = host("root");
    for (var at = handle(this); at !== null; at = host("parent", at)) if (at === root) return true;
    return false;
  },
  ownerDocument: function () { return documentNode; }
};
Object.keys(readers).forEach(function (name) { accessor(Node.prototype, name, readers[name]); });

function setText(value) {
  host("setText", handle(this), value === null || value === undefined ? "" : String(value));
}
["textContent", "innerText"].forEach(function (name) {
  accessor(Node.prototype, name, function () { return host("text", handle(this)); }, setText);
});
accessor(CharacterData.prototype, "data", function () { return host("text", handle(this)); }, setText);
accessor(CharacterData.prototype, "nodeValue", function () { return host("text", handle(this)); }, setText);

methods(Node.prototype, {
  appendChild: function (child) { host("insert", handle(this), handle(child), null); return child; },
  insertBefore: function (child, before) {
    host("insert", handle(this), handle(child), before ? handle(before) : null);
    return child;
  },
  removeChild: function (child) {
    if (child.parentNode !== this) throw new TypeError("not a child of this node");
    host("remove", handle(child));
    return child;
  },
  replaceChild: function (child, old) {
    if (old.parentNode !== this) throw new TypeError("not a child of this node");
    if (child !== old) {
      host("insert", handle(this), handle(child), handle(old));
      host("remove", handle(old));
    }
    return old;
  },
  remove: function () { host("remove", handle(this)); },
  append: function (...things) {
    var parent = handle(this);
    handles(things).forEach(function (child) { host("insert", parent, child, null); });
  },
  prepend: function (...things) {
    var parent = handle(this);
    var first = host("children", parent, false)[0];
    handles(things).forEach(function (child) {
      host("insert", parent, child, first === undefined ? null : first);
    });
  },
  replaceChildren: function (...things) {
    var parent = handle(this);
    var added = handles(things);
    host("children", parent, false).forEach(function (child) { host("remove", child); });
    added.forEach(function (child) { host("insert", parent, child, null); });
  },
  cloneNode: function (deep) { return wrap(host("clone", handle(this), !!deep)); },
  contains: function (other) {
    if (!other) return false;
    var wanted = handle(this);
    for (var at = handle(other); at !== null; at = host("parent", at)) if (at === wanted) return true;
    return false;
  },
  hasChildNodes: function () { return host("children", handle(this), false).length > 0; }
});

// ---- Elements ----

function queries(on) {
  methods(on, {
    querySelector: function (selector) {
      return wrap(host("query", handle(this), String(selector), true));
    },
    querySelectorAll: function (selector) {
      return wrapAll(host("query", handle(this), String(selector), false));
    },
    getElementsByTagName: function (tag) {
      return this.querySelectorAll(tag === "*" ? "*" : String(tag).toLowerCase());
    },
    getElementsByClassName: function (names) {
      var list = tokens(String(names));
      return list.length ? this.querySelectorAll("." + list.join(".")) : [];
    }
  });
}
queries(Element.prototype);
queries(Document.prototype);

function tokens(value) {
  return value.replaceAll("\t", " ").replaceAll("\n", " ").replaceAll("\r", " ")
    .replaceAll("\f", " ").split(" ").filter(function (part) { return part !== ""; });
}

methods(Element.prototype, {
  getAttribute: function (name) { return host("attr", handle(this), String(name)); },
  setAttribute: function (name, value) { host("setAttr", handle(this), String(name), String(value)); },
  removeAttribute: function (name) { host("removeAttr", handle(this), String(name)); },
  hasAttribute: function (name) { return host("attr", handle(this), String(name)) !== null; },
  toggleAttribute: function (name, force) {
    var want = force === undefined ? !this.hasAttribute(name) : !!force;
    if (want) this.setAttribute(name, ""); else this.removeAttribute(name);
    return want;
  },
  matches: function (selector) { return host("matches", handle(this), String(selector)); },
  closest: function (selector) {
    for (var at = this; at && at.nodeType === 1; at = at.parentNode) {
      if (at.matches(selector)) return at;
    }
    return null;
  },
  focus: function () {},
  blur: function () {},
  scrollIntoView: function () {},
  click: function () {
    var kind = this.localName === "input" ? this.type.toLowerCase() : "";
    if (kind !== "checkbox" && kind !== "radio") { dispatch(this, "click"); return; }
    var was = this.checked;
    this.checked = kind === "radio" || !was;
    if (!dispatch(this, "click")) { this.checked = was; return; }
    if (this.checked !== was) { dispatch(this, "input"); dispatch(this, "change"); }
  }
});

accessor(Element.prototype, "tagName", function () {
  return host("tag", handle(this)).toUpperCase();
});
accessor(Element.prototype, "localName", function () { return host("tag", handle(this)); });
accessor(Element.prototype, "innerHTML",
  function () { return host("markup", handle(this), false); },
  function (value) { host("setMarkup", handle(this), String(value)); });
accessor(Element.prototype, "outerHTML", function () { return host("markup", handle(this), true); });

// Attributes that are read and written as properties.
function reflect(property, attribute) {
  accessor(Element.prototype, property,
    function () { var value = this.getAttribute(attribute); return value === null ? "" : value; },
    function (value) { this.setAttribute(attribute, value); });
}
[["id", "id"], ["className", "class"], ["title", "title"], ["href", "href"], ["src", "src"],
 ["alt", "alt"], ["name", "name"], ["type", "type"], ["placeholder", "placeholder"],
 ["htmlFor", "for"], ["rel", "rel"], ["lang", "lang"], ["role", "role"]].forEach(function (pair) {
  reflect(pair[0], pair[1]);
});
["hidden", "disabled", "readOnly", "required", "open", "selected", "multiple"].forEach(function (name) {
  var attribute = name.toLowerCase();
  accessor(Element.prototype, name,
    function () { return this.hasAttribute(attribute); },
    function (value) { this.toggleAttribute(attribute, !!value); });
});
accessor(Element.prototype, "value",
  function () { return host("value", handle(this)); },
  function (value) { host("setValue", handle(this), value === null ? "" : String(value)); });
accessor(Element.prototype, "checked",
  function () { return host("checked", handle(this)); },
  function (value) { host("setChecked", handle(this), !!value); });

accessor(Element.prototype, "classList", function () {
  var element = this;
  function read() {
    var all = tokens(element.className);
    return all.filter(function (name, at) { return all.indexOf(name) === at; });
  }
  function write(list) { element.setAttribute("class", list.join(" ")); }
  return {
    get length() { return read().length; },
    item: function (at) { return read()[at] || null; },
    contains: function (name) { return read().includes(String(name)); },
    add: function (...names) {
      var list = read();
      names.forEach(function (name) { if (!list.includes(String(name))) list.push(String(name)); });
      write(list);
    },
    remove: function (...names) {
      var gone = names.map(String);
      write(read().filter(function (name) { return !gone.includes(name); }));
    },
    toggle: function (name, force) {
      var want = force === undefined ? !this.contains(name) : !!force;
      if (want) this.add(name); else this.remove(name);
      return want;
    },
    replace: function (old, name) {
      if (!this.contains(old)) return false;
      write(read().map(function (at) { return at === String(old) ? String(name) : at; }));
      return true;
    },
    forEach: function (each) { read().forEach(each); },
    toString: function () { return element.className; }
  };
});

accessor(Element.prototype, "dataset", function () {
  // A copy: writing to it does not change the element.
  var data = {};
  host("attrNames", handle(this)).forEach(function (name) {
    if (name.startsWith("data-")) {
      var parts = name.slice(5).split("-");
      var key = parts.map(function (part, at) {
        return at ? part.charAt(0).toUpperCase() + part.slice(1) : part;
      }).join("");
      data[key] = this.getAttribute(name);
    }
  }.bind(this));
  return data;
});

// ---- The `style` attribute ----

// Splits declarations at the semicolons that are not inside quotes or brackets.
function declarations(text) {
  var list = [], start = 0, depth = 0, quote = "";
  for (var at = 0; at <= text.length; at++) {
    var c = text[at];
    if (quote) { if (c === "\\") at++; else if (c === quote) quote = ""; if (at < text.length) continue; }
    if (c === "\"" || c === "'") quote = c;
    else if (c === "(") depth++;
    else if (c === ")") depth--;
    if (at >= text.length || (c === ";" && depth <= 0)) {
      var part = text.slice(start, at);
      var colon = part.indexOf(":");
      if (colon > 0) list.push([part.slice(0, colon).trim(), part.slice(colon + 1).trim()]);
      start = at + 1;
    }
  }
  return list;
}
function writeStyle(element, list) {
  element.setAttribute("style", list.map(function (d) { return d[0] + ": " + d[1] + ";"; }).join(" "));
}
function property(name) {
  return name.startsWith("--") ? name : name.toLowerCase();
}
function cssName(name) {
  if (name === "cssFloat") return "float";
  var out = "";
  for (var c of name) out += c !== c.toLowerCase() ? "-" + c.toLowerCase() : c;
  return out;
}

var Style = {};
methods(Style, {
  getPropertyValue: function (name) {
    var wanted = property(String(name)), found = "";
    declarations(this.__element.getAttribute("style") || "").forEach(function (d) {
      if (property(d[0]) === wanted) found = d[1];
    });
    return found;
  },
  setProperty: function (name, value, priority) {
    var wanted = property(String(name));
    var list = declarations(this.__element.getAttribute("style") || "")
      .filter(function (d) { return property(d[0]) !== wanted; });
    value = value === null || value === undefined ? "" : String(value);
    if (value !== "") list.push([wanted, priority ? value + " !" + priority : value]);
    writeStyle(this.__element, list);
  },
  removeProperty: function (name) {
    var old = this.getPropertyValue(name);
    this.setProperty(name, "");
    return old;
  }
});
accessor(Style, "cssText",
  function () { return this.__element.getAttribute("style") || ""; },
  function (value) { this.__element.setAttribute("style", value); });
("color background backgroundColor backgroundImage display visibility width height minWidth " +
 "minHeight maxWidth maxHeight margin marginTop marginRight marginBottom marginLeft padding " +
 "paddingTop paddingRight paddingBottom paddingLeft border borderTop borderBottom borderColor " +
 "borderWidth borderStyle borderRadius boxShadow boxSizing font fontSize fontWeight fontStyle " +
 "fontFamily lineHeight letterSpacing textAlign textDecoration textTransform whiteSpace opacity " +
 "position top left right bottom zIndex overflow overflowX overflowY transform transition flex " +
 "flexDirection flexWrap flexGrow justifyContent alignItems alignSelf gap gridTemplateColumns " +
 "cursor cssFloat clear verticalAlign outline listStyle").split(" ").forEach(function (name) {
  var css = cssName(name);
  accessor(Style, name,
    function () { return this.getPropertyValue(css); },
    function (value) { this.setProperty(css, value); });
});
accessor(Element.prototype, "style",
  function () {
    var style = Object.create(Style);
    hidden(style, "__element", this);
    return style;
  },
  function (value) { this.setAttribute("style", value); });

// ---- The document ----

var documentNode = wrap(host("root"));
var state = "loading";

function rootElement() { return wrap(host("part", host("root"), "html")); }
function part(tag) {
  var html = rootElement();
  return html ? wrap(host("part", handle(html), tag)) : null;
}
accessor(documentNode, "documentElement", rootElement);
accessor(documentNode, "head", function () { return part("head"); });
accessor(documentNode, "body", function () { return part("body"); });
accessor(documentNode, "readyState", function () { return state; });
accessor(documentNode, "title",
  function () {
    var title = documentNode.querySelector("title");
    return title ? title.textContent.trim() : "";
  },
  function (value) {
    var title = documentNode.querySelector("title");
    if (!title && documentNode.head) title = documentNode.head.appendChild(documentNode.createElement("title"));
    if (title) title.textContent = value;
  });
// Cookies are not kept.
accessor(documentNode, "cookie", function () { return ""; }, function () {});
methods(documentNode, {
  getElementById: function (id) { return wrap(host("byId", String(id))); },
  createElement: function (tag) { return wrap(host("create", String(tag))); },
  createElementNS: function (namespace, tag) { return wrap(host("create", String(tag))); },
  createTextNode: function (text) { return wrap(host("createText", String(text))); },
  createComment: function (text) { return wrap(host("createComment", String(text))); }
});

// ---- Events ----

// For each target and type of event, who asked to hear of it.
var listening = Object.create(null);

function keyOf(target) { return target === global ? "window" : String(handle(target)); }
function hear(target, type) {
  if (type === "click") host("listen", target === global ? host("root") : handle(target));
}
function addEventListener(type, listener, options) {
  var target = this === undefined || this === null ? global : this;
  if (typeof listener !== "function" && !(listener && typeof listener.handleEvent === "function")) return;
  var key = keyOf(target);
  var types = listening[key] || (listening[key] = Object.create(null));
  var list = types[type] || (types[type] = []);
  var capture = options === true || !!(options && options.capture);
  for (var entry of list) if (entry.listener === listener && entry.capture === capture) return;
  list.push({ listener: listener, capture: capture, once: !!(options && options.once) });
  hear(target, String(type));
}
function removeEventListener(type, listener, options) {
  var target = this === undefined || this === null ? global : this;
  var types = listening[keyOf(target)];
  var list = types && types[type];
  if (!list) return;
  var capture = options === true || !!(options && options.capture);
  var at = list.findIndex(function (e) { return e.listener === listener && e.capture === capture; });
  if (at >= 0) list.splice(at, 1);
}

function report(error) { host("report", String(error)); }

// The `on...` property of a target, or for an element the attribute.
function handlerOf(target, type) {
  var name = "on" + type;
  var handler = target[name];
  if (typeof handler === "function") return handler;
  var element = target === global && type === "load" ? documentNode.body : target;
  if (!element || element === global || element.nodeType !== 1) return null;
  var written = element.getAttribute(name);
  return written === null ? null : compile(written);
}

function deliver(target, event, capturing) {
  event.currentTarget = target;
  var types = listening[keyOf(target)];
  var list = types && types[event.type];
  if (list) {
    for (var entry of list.slice()) {
      if (entry.capture !== capturing) continue;
      if (entry.once) removeEventListener.call(target, event.type, entry.listener, entry.capture);
      try {
        var listener = entry.listener;
        if (typeof listener === "function") listener.call(target, event);
        else listener.handleEvent(event);
      } catch (error) { report(error); }
      if (event.halted) return;
    }
  }
  if (!capturing) {
    try {
      var handler = handlerOf(target, event.type);
      if (handler && handler.call(target, event) === false) event.preventDefault();
    } catch (error) { report(error); }
  }
}

var quiet = ["load", "focus", "blur"];

function dispatch(target, type, extra) {
  var bubbles = !quiet.includes(type);
  var event = {
    type: type, target: target, srcElement: target, currentTarget: null, bubbles: bubbles,
    cancelable: true, defaultPrevented: false, isTrusted: true, timeStamp: host("now"),
    stopped: false, halted: false,
    preventDefault: function () { this.defaultPrevented = true; },
    stopPropagation: function () { this.stopped = true; },
    stopImmediatePropagation: function () { this.stopped = true; this.halted = true; }
  };
  if (extra) Object.assign(event, extra);
  var path = [];
  if (target !== global) {
    for (var at = target.parentNode; at; at = at.parentNode) path.push(at);
    path.push(global);
  }
  for (var i = path.length - 1; i >= 0 && !event.stopped; i--) deliver(path[i], event, true);
  if (!event.stopped) deliver(target, event, true);
  if (!event.halted) deliver(target, event, false);
  if (bubbles) for (var j = 0; j < path.length && !event.stopped; j++) deliver(path[j], event, false);
  event.currentTarget = null;
  return !event.defaultPrevented;
}

function Event(type, options) {
  this.type = String(type);
  this.bubbles = !!(options && options.bubbles);
  this.detail = options && options.detail;
}
function sent(event) { return dispatch(this, event.type, { detail: event.detail }); }
methods(Node.prototype, {
  addEventListener: addEventListener,
  removeEventListener: removeEventListener,
  dispatchEvent: sent
});

// A click handler set as a property has to be heard of, to be clickable.
accessor(Node.prototype, "onclick",
  function () { return this.__onclick || null; },
  function (handler) { hidden(this, "__onclick", handler); hear(this, "click"); });

// ---- Timers ----

var timers = [];
var nextTimer = 1;

function schedule() {
  var soonest = null;
  for (var timer of timers) if (soonest === null || timer.at < soonest) soonest = timer.at;
  host("wake", soonest);
}
function addTimer(run, delay, every, args) {
  if (typeof run !== "function") return 0;
  if (timers.length >= 1000) throw new RangeError("too many timers");
  delay = Math.max(Number(delay) || 0, every ? 10 : 0);
  var timer = { id: nextTimer++, at: host("now") + delay, run: run, every: every ? delay : 0, args: args };
  timers.push(timer);
  schedule();
  return timer.id;
}
function clearTimer(id) {
  var at = timers.findIndex(function (t) { return t.id === id; });
  if (at >= 0) { timers.splice(at, 1); schedule(); }
}
function runTimers() {
  var now = host("now");
  var due = timers.filter(function (t) { return t.at <= now; })
    .sort(function (a, b) { return a.at - b.at || a.id - b.id; });
  for (var timer of due) {
    if (!timers.includes(timer)) continue;
    if (timer.every) timer.at = now + timer.every;
    else timers.splice(timers.indexOf(timer), 1);
    try { timer.run.apply(undefined, timer.args); } catch (error) { report(error); }
  }
  schedule();
}

// ---- The window ----

var store = Object.create(null);
var localStorage = {
  // Kept only as long as the page is.
  getItem: function (key) { var v = store[key]; return v === undefined ? null : v; },
  setItem: function (key, value) { store[key] = String(value); },
  removeItem: function (key) { delete store[key]; },
  clear: function () { store = Object.create(null); }
};

var parts = host("location");
var location = {
  href: parts[0], protocol: parts[1], host: parts[2], hostname: parts[3], port: parts[4],
  pathname: parts[5], search: parts[6], hash: parts[7], origin: parts[8],
  toString: function () { return parts[0]; }
};
Object.freeze(location);

methods(global, {
  window: global, self: global, document: documentNode, location: location,
  navigator: Object.freeze({ userAgent: "Oxide", language: "en-US", languages: ["en-US"], onLine: true }),
  localStorage: localStorage, sessionStorage: localStorage,
  EventTarget: EventTarget, Node: Node, Element: Element, HTMLElement: HTMLElement,
  Text: Text, Comment: Comment, Document: Document, Event: Event, CustomEvent: Event,
  addEventListener: addEventListener, removeEventListener: removeEventListener, dispatchEvent: sent,
  setTimeout: function (run, delay, ...args) { return addTimer(run, delay, false, args); },
  setInterval: function (run, delay, ...args) { return addTimer(run, delay, true, args); },
  clearTimeout: clearTimer,
  clearInterval: clearTimer,
  requestAnimationFrame: function (run) {
    return addTimer(function () { run(host("now")); }, 16, false, []);
  },
  cancelAnimationFrame: clearTimer,
  alert: function (message) { host("alert", String(message)); },
  confirm: function () { return false; },
  prompt: function () { return null; }
});
accessor(global, "innerWidth", function () { return host("viewport")[0]; });
accessor(global, "innerHeight", function () { return host("viewport")[1]; });
accessor(global, "onclick",
  function () { return this.__onclick || null; },
  function (handler) { hidden(global, "__onclick", handler); hear(global, "click"); });

// What the engine calls.
return {
  event: function (number, type, key) {
    var target = number === null ? global : wrap(number);
    return dispatch(target, type, key === undefined ? null : { key: key });
  },
  loaded: function () {
    state = "interactive";
    dispatch(documentNode, "DOMContentLoaded");
    state = "complete";
    dispatch(global, "load");
  },
  timers: runTimers
};
});
