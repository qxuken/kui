// Two independent throwaway browser contexts. Never drive a personal profile.
import { chromium } from "playwright-core";
import { createInterface } from "node:readline";
const browser = await chromium.launch({
  headless: true,
  ...(process.env.KUI_CHROMIUM
    ? { executablePath: process.env.KUI_CHROMIUM }
    : { channel: "chrome" }),
});
const pages = new Map();

async function enterDemo(
  page,
  launch,
  user,
  keycloak,
  portalOrigin,
  issuerOrigin,
) {
  if (new URL(launch).origin !== portalOrigin) throw Error("unexpected portal");
  if (
    (!/^http:\/\/127\.0\.0\.1:\d+$/.test(portalOrigin) &&
      !(keycloak && /^https:\/\/[a-z0-9.-]+$/.test(portalOrigin))) ||
    !/^\/open\/[a-f0-9]{64}$/.test(launch.slice(portalOrigin.length))
  )
    throw Error("expected a disposable portal");
  await page.goto(launch);
  const login = keycloak ? "#username" : "input[name=login]";
  await page
    .locator(`${login}, h1:text-is('Sign-in incomplete')`)
    .first()
    .waitFor();
  if (!(await page.locator(login).count())) return;
  // Only submit fictional credentials to a disposable loopback provider.
  const issuer = new URL(page.url());
  if (
    issuer.origin !== issuerOrigin ||
    !/^https?:\/\/localhost:\d+$/.test(issuer.origin) ||
    (keycloak && !issuer.pathname.startsWith("/realms/kui-demo/"))
  )
    throw Error("expected a disposable issuer");
  await page.locator(login).fill(user);
  await page
    .locator(keycloak ? "#password" : "input[name=password]")
    .fill("fictional-demo");
  await page.locator(keycloak ? "#kc-login" : ".login-submit").click();
  if (!keycloak) {
    await page
      .locator(
        ".login-submit, h1:text-is('Sign-in incomplete'), h1:text-is('Approve sign-in?')",
      )
      .first()
      .waitFor();
    if (await page.locator("[value=consent]").count())
      await page.locator(".login-submit").click();
  }
}

console.log("ready");
for await (const line of createInterface({ input: process.stdin })) {
  const {
    url,
    launch,
    user,
    approve,
    keycloak,
    expectedSubject,
    expectedRequest,
    expectedSite,
    portalOrigin,
    issuerOrigin,
  } = JSON.parse(line);
  let page = pages.get(url);
  if (!approve) {
    if (page) await page.context().close();
    page = await browser.newPage({ serviceWorkers: "block" });
    await page.route("**/*", (route) =>
      [portalOrigin, issuerOrigin].includes(
        new URL(route.request().url()).origin,
      )
        ? route.continue()
        : route.abort(),
    );
    page.setDefaultTimeout(8000);
    pages.set(url, page);
  }
  try {
    if (approve) {
      if (page.url() !== portalOrigin + "/consent")
        throw Error("expected portal consent");
      await page.getByText("Approve sign-in", { exact: true }).click();
    } else {
      await enterDemo(page, launch, user, keycloak, portalOrigin, issuerOrigin);
    }
    await page
      .getByRole("heading", {
        name: /^(Sign-in incomplete|Approve sign-in\?|Sign-in approved)$/,
      })
      .waitFor();
    const title = await page.title();
    if (title === "Approve sign-in?") {
      const sites = (await page.locator("header").textContent())
        .split("/")
        .at(-1)
        .split("·")
        .map((s) => s.trim());
      if (!sites.includes(expectedSite)) throw Error("unexpected site");
      const summary = await page.locator("strong").allTextContents();
      if (summary.length !== 1 || summary[0] !== (expectedSubject ?? user))
        throw Error("wrong subject");
      if (
        expectedRequest &&
        (await page.locator("code").textContent()) !== expectedRequest
      )
        throw Error("wrong request");
    }
    console.log(JSON.stringify({ title }));
  } catch (e) {
    console.error("Browser check failed", e.name);
    console.log("{}");
  }
}
await browser.close();
