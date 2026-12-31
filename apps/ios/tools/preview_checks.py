"""Exercise the local SwiftUI WebAssembly viewer. These are not Apple device tests."""

import argparse
from pathlib import Path
import shutil

from playwright.sync_api import expect, sync_playwright


class Preview:
    def __init__(self, browser, port, output, width, height):
        self.output = output
        self.errors = []
        self.page = browser.new_page(
            viewport={"width": width, "height": height + 80}, color_scheme="light",
            reduced_motion="reduce", device_scale_factor=1,
        )
        self.page.set_default_timeout(10_000)
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))
        origin = f"http://127.0.0.1:{port}/"
        self.page.route("**/*", lambda route: route.continue_()
                        if route.request.url.startswith(origin) else route.abort())
        self.page.goto(origin + "?device=window")
        self.viewer = self.page.frame_locator("iframe")
        self.screen = self.viewer.locator("#screen iframe")
        self.app = self.screen.content_frame
        self.screen.wait_for(state="visible", timeout=45_000)
        self.app.locator("body").wait_for(state="visible", timeout=45_000)
        self.button("Offline demo controls").wait_for(state="visible", timeout=45_000)
        self.resize(width, height)

    def resize(self, width, height):
        # The viewer's controls take a different amount of space at each width.
        for _ in range(4):
            self.page.wait_for_timeout(400)
            box = self.screen.bounding_box()
            if (round(box["width"]), round(box["height"])) == (width, height):
                return
            extra = self.page.viewport_size["height"] - round(box["height"])
            self.page.set_viewport_size({"width": width, "height": height + extra})
        raise AssertionError(f"Expected {width} × {height}, found {box}")

    def role(self, kind, name):
        return self.app.get_by_role(kind, name=name, exact=True)

    def button(self, name):
        return self.role("button", name)

    def text(self, value):
        # The viewer retains the hidden Chats list and its last-message snippets.
        return self.app.get_by_text(value, exact=True).filter(visible=True)

    def menu(self, item, kind="menuitem"):
        self.button("Offline demo controls").click()
        self.role(kind, item).click()

    @property
    def field(self):
        return self.app.get_by_role("textbox")

    def type(self, value):
        self.field.click()
        self.page.keyboard.insert_text(value)
        expect(self.field).to_have_value(value)

    def capture(self, name):
        self.page.wait_for_timeout(450)
        assert not self.errors, self.errors
        self.screen.screenshot(path=self.output / f"{name}.png")
        print(f"Captured {name}", flush=True)

    def check_heading(self, name):
        title = self.role("heading", name)
        expect(title).to_be_visible()
        content, width, height, available = title.evaluate(
            "e => [e.scrollWidth, e.clientWidth, e.scrollHeight, e.clientHeight]"
        )
        print(f"{name}: content {content} × {height}, available {width} × {available}", flush=True)
        assert content <= width and height <= available
        box = title.bounding_box()
        assert 0 <= box["x"] and box["x"] + box["width"] <= self.page.viewport_size["width"]

    def finish(self):
        assert not self.errors, self.errors
        self.page.close()


def compact(browser, args):
    p = Preview(browser, args.port, args.output, 390, 844)
    for agent in ["Pico", "Lumen"]:
        expect(p.role("heading", agent + " · Working")).to_be_visible()
    p.menu("Next agent update")
    expect(p.role("heading", "Pico · Answered")).to_be_visible()
    expect(p.role("heading", "Lumen · Working")).to_be_visible()
    p.capture("phone-agents")
    p.button("Reply to Pico at 9:13").click()
    question = "Can we use the west entrance?"
    p.type(question)
    p.page.keyboard.press("Meta+.")
    expect(p.button("Cancel reply")).to_have_count(0)
    expect(p.field).to_have_value(question)
    p.button("Reply to Pico at 9:13").click()
    p.menu("Pause updates")
    p.button("Queue message").click()
    expect(p.text("Queued")).to_be_visible()
    newer = "I can bring spare copies."
    p.type(newer)
    p.menu("Reconnect read-only")
    expect(p.text("Not sent")).to_be_visible()
    expect(p.text(newer)).to_be_visible()
    expect(p.field).to_have_count(0)
    expect(p.button("Send now")).to_have_count(0)
    p.capture("phone-read-only")
    p.menu("Restore posting")
    expect(p.field).to_have_value(newer)
    expect(p.button("Edit")).to_have_count(0)
    p.capture("phone-restored")
    p.button("Send now").click()
    expect(p.button("Reply to your message, " + question)).to_have_count(1)
    expect(p.field).to_have_value(newer)
    p.menu("Lose next send confirmation", "menuitemcheckbox")
    p.page.keyboard.press("Meta+Enter")
    expect(p.text("Waiting for confirmation")).to_be_visible()
    p.menu("Reconnect after 24 hours")
    expect(p.text("Delivery unknown")).to_be_visible()
    p.capture("phone-expired")
    p.button("Send again").click()
    expect(p.role("alertdialog", "Send as a new message?")).to_be_visible()
    p.capture("phone-confirmation")
    p.button("Cancel").click()
    p.button("Dismiss").click()
    p.button("Discard local copy").click()
    expect(p.text(newer)).to_have_count(1)
    expect(p.text("Delivery unknown")).to_have_count(0)
    p.menu("Lose next send confirmation", "menuitemcheckbox")
    p.type("Second proof")
    p.button("Send message").click()
    p.menu("Reconnect after 24 hours")
    p.button("Send again").click()
    p.button("Send as new").click()
    expect(p.text("Delivery unknown")).to_have_count(0)
    expect(p.button("Reply to your message, Second proof")).to_have_count(2)
    p.viewer.get_by_role("button", name="Reload app").click()
    expect(p.role("heading", "Pico · Working")).to_be_visible(timeout=30_000)
    expect(p.text("Second proof")).to_have_count(0)
    p.button("Reply to Pico at 9:13").click()
    expect(p.button("Cancel reply")).to_be_visible()
    p.menu("Make read-only")
    expect(p.text("Saved draft")).to_be_visible()
    expect(p.text("The ridge loop opens at 8 am.")).to_have_count(2)
    p.menu("Restore posting")
    expect(p.button("Cancel reply")).to_be_visible()
    p.type("Can we take the first trail?")
    p.menu("Lose next send confirmation", "menuitemcheckbox")
    p.button("Send message").click()
    expect(p.text("Waiting for confirmation")).to_be_visible()
    p.button("Reconnect").click()
    expect(p.button("Reply to your message, Can we take the first trail?")).to_have_count(1)
    expect(p.text("Waiting for confirmation")).to_have_count(0)
    p.finish()


def adaptive(browser, args):
    p = Preview(browser, args.port, args.output, 1194, 834)
    p.menu("Next agent update")
    p.button("Reply to Pico at 9:13").click()
    question = "Does the trailhead have a water tap?"
    p.type(question)
    p.capture("pad-reply")
    p.menu("Switch to Jules")
    expect(p.role("heading", "Bindery")).to_be_visible()
    expect(p.text("Field guide")).to_have_count(0)
    expect(p.text("Pico")).to_have_count(0)
    expect(p.field).to_have_value("")
    p.type("Please set aside three copies.")
    p.page.keyboard.press("Meta+Enter")
    expect(p.button("Reply to your message, Please set aside three copies.")).to_have_count(1)
    p.capture("pad-jules")
    p.button("Press notices Proofs are due by 3 pm. Use the north tray for folded maps.").click()
    expect(p.text("This chat is read-only.")).to_be_visible()
    expect(p.field).to_have_count(0)
    p.button("Select a paper stock PS-4 · Done").click()
    expect(p.text("This task is read-only.")).to_be_visible()
    expect(p.button("Review")).to_have_count(0)
    p.button("Reed I left the stock samples on your desk.").click()
    p.type("For the binder only.")
    p.menu("Switch to Robin")
    expect(p.field).to_have_value(question)
    expect(p.button("Cancel reply")).to_be_visible()
    expect(p.text("Bindery")).to_have_count(0)
    p.resize(507, 900)
    expect(p.role("tab", "Chats")).to_be_visible()
    expect(p.field).to_have_value(question)
    p.menu("Pause updates")
    expect(p.button("Queue message")).to_be_enabled()
    assert p.button("Reconnect").bounding_box()["height"] >= 44
    p.capture("split-queue")
    p.page.keyboard.press("Meta+Shift+r")
    expect(p.button("Reconnect")).to_have_count(0)
    expect(p.button("Send message")).to_be_enabled()
    expect(p.field).to_have_value(question)
    p.field.click()
    p.page.keyboard.press("Meta+Enter")
    expect(p.button("Reply to your message, " + question)).to_have_count(1)
    p.button("Ridge map proof").click()
    p.type("Please check the north side.")
    # A 600-wide regular window used to clip the thread name next to the sidebar.
    for width in (600, 720, 507):
        p.resize(width, 900)
        p.check_heading("Ridge map proof")
        expect(p.field).to_have_value("Please check the north side.")
        if width < 720:
            expect(p.role("tab", "Chats")).to_be_visible()
        else:
            expect(p.role("heading", "Workspace")).to_be_visible()
    p.button("Back").click()
    expect(p.role("heading", "Trail maps")).to_be_visible()
    p.button("Back").click()
    p.button("Ridge map proof Draft").click()
    expect(p.field).to_have_value("Please check the north side.")
    p.resize(834, 1194)
    expect(p.field).to_have_value("Please check the north side.")
    p.button("FG-12 · In progress").click()
    p.menu("Pause updates")
    expect(p.button("Review")).to_be_disabled()
    p.button("Reconnect").click()
    p.button("Review").click()
    expect(p.role("listitem", "Current status, Review")).to_be_visible()
    p.page.emulate_media(color_scheme="dark")
    p.capture("pad-task-dark")
    p.button("Ridge map proof").click()
    expect(p.button("FG-12 · Review")).to_be_visible()
    expect(p.field).to_have_value("Please check the north side.")
    p.menu("Next agent update")
    expect(p.text("Both crossings now use the footbridge symbol.")).to_be_visible()
    p.resize(1180, 820)
    p.capture("pad-thread-dark")
    p.menu("Switch to Jules")
    expect(p.field).to_have_value("For the binder only.")
    p.button("Bindery Please set aside three copies.").click()
    expect(p.button("Reply to your message, Please set aside three copies.")).to_have_count(1)
    p.menu("Reset sample")
    p.button("Cancel").click()
    expect(p.button("Reply to your message, Please set aside three copies.")).to_have_count(1)
    p.menu("Reset sample")
    p.button("Reset sample").click()
    expect(p.button("Reply to your message, Please set aside three copies.")).to_have_count(0)
    p.menu("Switch to Robin")
    expect(p.button("FG-12 · Review")).to_be_visible()
    expect(p.field).to_have_value("Please check the north side.")
    p.finish()


def accessibility(browser, args):
    p = Preview(browser, args.large_port, args.output, 320, 754)
    for name in ["Trail maps", "Ridge map proof"]:
        if name != "Trail maps":
            p.button(name).click()
        p.check_heading(name)
        p.capture("large-room" if name == "Trail maps" else "large-thread")
    p.menu("Pause updates")
    p.type("Ready.")
    for name in ["Queue message", "Reconnect"]:
        box = p.button(name).bounding_box()
        assert 0 <= box["x"] and box["x"] + box["width"] <= 320 and box["height"] >= 44
    phone_height = p.button("Reconnect").bounding_box()["height"]
    p.resize(600, 770)
    expect(p.role("tab", "Chats")).to_be_visible()
    expect(p.field).to_have_value("Ready.")
    assert p.button("Reconnect").bounding_box()["height"] <= phone_height + 1
    p.capture("large-split")
    p.button("Queue message").click()
    p.menu("Reconnect read-only")
    p.resize(1024, 1024)
    p.check_heading("Workspace")
    expect(p.text("Pending")).to_be_visible()
    expect(p.button("Send now")).to_have_count(0)
    p.menu("Restore posting")
    p.button("Dismiss").scroll_into_view_if_needed()
    p.capture("large-review")
    p.button("Edit").click()
    expect(p.field).to_have_value("Ready.")
    p.resize(320, 754)
    expect(p.field).to_have_value("Ready.")
    p.finish()


def large_text(browser, args):
    # The largest non-accessibility setting uses an inline composer.
    p = Preview(browser, args.text_port, args.output, 320, 754)
    p.button("Ridge map proof").click()
    p.type("Ready.")
    p.menu("Pause updates")
    for width, height in [(320, 754), (390, 844), (600, 770), (720, 900), (834, 1194), (1024, 768)]:
        p.resize(width, height)
        p.check_heading("Ridge map proof")
        expect(p.field).to_have_value("Ready.")
        reconnect = p.button("Reconnect").bounding_box()
        queue = p.button("Queue message").bounding_box()
        assert 0 <= reconnect["x"] and reconnect["x"] + reconnect["width"] <= width
        assert reconnect["height"] <= queue["height"] + 1
        if width == 320:
            p.capture("thread-text")
    p.finish()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, help="Unmodified app")
    parser.add_argument("--large-port", type=int, help="App with accessibility5")
    parser.add_argument("--text-port", type=int, help="App with xxxLarge")
    parser.add_argument("--output", type=Path, default=Path(".build/browser"))
    checks = {compact: "port", adaptive: "port", accessibility: "large_port", large_text: "text_port"}
    parser.add_argument("--only", choices=[check.__name__ for check in checks])
    args = parser.parse_args()
    active = [check for check in checks if not args.only or check.__name__ == args.only]
    for check in active:
        if not getattr(args, checks[check]):
            parser.error(f"{check.__name__} requires --{checks[check].replace('_', '-')}")
    args.output.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=shutil.which("chromium"))
        for check in active:
            try:
                check(browser, args)
            except Exception:
                if browser.contexts and browser.contexts[-1].pages:
                    page = browser.contexts[-1].pages[-1]
                    print(page.frames[-1].locator("body").aria_snapshot()[:2400], flush=True)
                    page.screenshot(path=args.output / f"{check.__name__}-failure.png")
                raise
            print(f"Passed {check.__name__}", flush=True)
        browser.close()
