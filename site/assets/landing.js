const copy = document.querySelector("#copy-install");
const installCommand = document.querySelector("#install-command");
const copyStatus = document.querySelector("#copy-status");
let copyFeedback;

if (navigator.clipboard?.writeText) {
    copy.hidden = false;
    copy.addEventListener("click", async () => {
        clearTimeout(copyFeedback);
        try {
            await navigator.clipboard.writeText(installCommand.textContent);
            copy.textContent = "Copied";
            copyStatus.textContent = "Install commands copied.";
        } catch {
            const range = document.createRange();
            range.selectNodeContents(installCommand);
            const selection = window.getSelection();
            selection.removeAllRanges();
            selection.addRange(range);
            copy.textContent = "Selected";
            copyStatus.textContent = "Automatic copy failed. Copy the selected commands.";
        }
        copyFeedback = setTimeout(() => {
            copy.textContent = "Copy";
            copyStatus.textContent = "";
        }, 2000);
    });
}

const transcript = document.querySelector("#terminal-transcript");
const toggle = document.querySelector("#playback");
const details = document.querySelector("#transcript-details");
const motion = window.matchMedia("(prefers-reduced-motion: reduce)");

const readable = document.createElement("pre");
readable.textContent = transcript.textContent;
details.append(readable);
details.hidden = false;
transcript.setAttribute("aria-hidden", "true");
toggle.hidden = false;

const command = transcript.querySelector("[data-command]");
const letters = Array.from(command.textContent, (letter) => {
    const span = document.createElement("span");
    span.textContent = letter;
    return span;
});
command.replaceChildren(...letters);
const output = Array.from(transcript.querySelectorAll("[data-output]"));
const letterTime = 40;
const firstOutput = letters.length * letterTime + 240;
const blockTime = 860;
const duration = firstOutput + blockTime * (output.length - 1);

let state = "idle";
let elapsed = 0;
let segmentStarted;
let frame;
let inView = false;
let autoplay = !motion.matches;

function updateControl(label) {
    toggle.textContent = label;
    toggle.setAttribute("aria-label", `${label} terminal replay`);
}

function render(time) {
    const printed = Math.floor(time / letterTime);
    letters.forEach((letter, index) => {
        letter.classList.toggle("unprinted", index >= printed);
    });
    output.forEach((block, index) => {
        block.classList.toggle("unprinted", time < firstOutput + blockTime * index);
    });
}

function tick(now) {
    frame = undefined;
    const time = elapsed + now - segmentStarted;
    render(time);
    if (time < duration) {
        frame = requestAnimationFrame(tick);
    } else {
        state = "finished";
        updateControl("Replay");
    }
}

function resume() {
    if (frame !== undefined || !inView) return;
    segmentStarted = performance.now();
    frame = requestAnimationFrame(tick);
}

function suspend() {
    if (frame === undefined) return;
    cancelAnimationFrame(frame);
    frame = undefined;
    elapsed += performance.now() - segmentStarted;
}

function start() {
    autoplay = false;
    elapsed = 0;
    state = "playing";
    render(0);
    updateControl("Pause");
    resume();
}

function pause() {
    suspend();
    state = "paused";
    updateControl("Resume");
}

toggle.addEventListener("click", () => {
    if (state === "playing") {
        pause();
    } else if (state === "paused") {
        state = "playing";
        updateControl("Pause");
        resume();
    } else {
        start();
    }
});

details.addEventListener("toggle", () => {
    if (!details.open) return;
    autoplay = false;
    if (state === "playing") pause();
});

motion.addEventListener("change", (event) => {
    if (!event.matches) return;
    autoplay = false;
    suspend();
    state = "idle";
    render(duration);
    updateControl("Play");
});

const observer = new IntersectionObserver(([entry]) => {
    inView = entry.intersectionRatio >= 0.75;
    if (inView && state === "playing") {
        resume();
    } else if (!inView) {
        suspend();
    }
}, { threshold: 0.75 });
observer.observe(toggle.parentElement);

const commandObserver = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return;
    commandObserver.disconnect();
    if (autoplay) start();
});
commandObserver.observe(command);
