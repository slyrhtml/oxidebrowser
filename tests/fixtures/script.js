"use strict";

const byId = id => document.getElementById(id);
byId("heading").textContent = "JavaScript is on";

let total = 0;
byId("count").addEventListener("click", () => {
  total += 1;
  byId("total").textContent = total;
});

byId("card").onclick = function () {
  this.classList.toggle("on");
};

function addItem(text) {
  const item = document.createElement("li");
  item.textContent = text;
  item.addEventListener("click", () => item.classList.toggle("done"));
  byId("list").appendChild(item);
}
["first", "second"].forEach(addItem);

byId("item").addEventListener("input", event => {
  byId("echo").textContent = event.target.value;
});
byId("add").addEventListener("submit", event => {
  event.preventDefault();
  const field = byId("item");
  if (field.value.trim()) addItem(field.value.trim());
  field.value = "";
  byId("echo").textContent = "";
});

byId("links").addEventListener("click", event => {
  if (event.target.id === "kept") {
    event.preventDefault();
    byId("said").textContent = "Kept on this page.";
  }
});

let seconds = 0;
setInterval(() => { byId("clock").textContent = ++seconds; }, 1000);
