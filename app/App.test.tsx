// The Rust root tested from TypeScript: `nsh test` builds a headless runner
// with the crate, and `open(".")` starts the root (`nsh.json` "root").
// With no vault remembered, Corvi opens on its welcome screen.
import { expect, open, test } from "nsh/test";

test("first run offers a vault", async () => {
  const app = await open(".");
  expect(app.texts()).toContain("Mở thư mục làm kho…");
  expect(app.texts()).toContain("Tạo kho mẫu để thử");
});
