const docsSidebar = document.getElementById('mdbook-sidebar');
const docsSidebarButton = document.getElementById('mdbook-sidebar-toggle');
const docsSidebarCheckbox = document.getElementById('mdbook-sidebar-toggle-anchor');
const sidebarOverlay = window.matchMedia('(max-width: 959px)');
const themeToggle = document.getElementById('mdbook-theme-toggle');
const themeMenu = document.getElementById('mdbook-theme-list');
let themeTogglePointer = null;

function themeMenuIsOpen() {
    return themeToggle.getAttribute('aria-expanded') === 'true';
}

function closeThemeMenu(returnFocus = false) {
    themeToggle.setAttribute('aria-expanded', 'false');
    themeMenu.style.display = 'none';
    if (returnFocus) themeToggle.focus();
}

function syncThemeChoices() {
    for (const choice of themeMenu.querySelectorAll('button.theme')) {
        choice.setAttribute('aria-checked', String(choice.classList.contains('theme-selected')));
    }
}

// mdBook owns the saved theme, the arrow keys and the menu's open state.
syncThemeChoices();
new MutationObserver(syncThemeChoices).observe(themeMenu, { subtree: true, attributeFilter: ['class'] });
themeToggle.addEventListener('click', () => {
    if (themeMenuIsOpen()) themeMenu.querySelector('.theme-selected')?.focus();
});
themeMenu.addEventListener('click', event => {
    const choice = event.target.closest('button.theme');
    if (choice && event.target !== choice) {
        // mdBook's handler expects a click on the button itself.
        event.stopImmediatePropagation();
        choice.click();
    }
}, true);
themeMenu.addEventListener('click', event => {
    if (event.target.matches('button.theme')) closeThemeMenu(true);
});
for (const control of [themeMenu, themeToggle]) {
    control.addEventListener('focusout', event => {
        const insideThemeControls = target => themeToggle.contains(target) || themeMenu.contains(target);
        if (!themeMenuIsOpen() || insideThemeControls(event.relatedTarget)) return;
        // Let focus leave naturally instead of returning it to the toggle.
        event.stopImmediatePropagation();
        const dismiss = target => {
            if (themeTogglePointer === null && !insideThemeControls(target)) closeThemeMenu();
        };
        if (event.relatedTarget) dismiss(event.relatedTarget);
        else setTimeout(() => dismiss(document.activeElement), 0);
    }, true);
}
document.addEventListener('pointerdown', event => {
    if (themeToggle.contains(event.target)) {
        themeTogglePointer = event.pointerId;
    } else if (themeMenuIsOpen() && !themeMenu.contains(event.target)) {
        closeThemeMenu();
    }
});
for (const type of ['pointerup', 'pointercancel']) {
    document.addEventListener(type, event => {
        if (themeTogglePointer === event.pointerId) themeTogglePointer = null;
    }, true);
}

function toggleSidebar() {
    docsSidebarCheckbox.click();
    docsSidebar.inert = !docsSidebarCheckbox.checked;
}

docsSidebarButton.addEventListener('click', () => {
    toggleSidebar();
    if (docsSidebarCheckbox.checked) {
        const first = docsSidebar.querySelector('[aria-current="page"]') || docsSidebar.querySelector('a[href]');
        first?.focus();
    }
});

docsSidebar.addEventListener('focusout', event => {
    const next = event.relatedTarget;
    if (sidebarOverlay.matches && docsSidebarCheckbox.checked && next !== docsSidebarButton && !docsSidebar.contains(next)) {
        toggleSidebar();
    }
});

document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && themeMenuIsOpen()) {
        event.preventDefault();
        event.stopPropagation();
        closeThemeMenu(true);
        return;
    }
    const controlsSidebar = sidebarOverlay.matches || docsSidebar.contains(event.target);
    if (event.key === 'Escape' && docsSidebarCheckbox.checked && controlsSidebar) {
        event.preventDefault();
        event.stopPropagation();
        toggleSidebar();
        docsSidebarButton.focus();
    }
}, true);

const docsSearch = document.getElementById('mdbook-searchbar');
if (docsSearch) {
    // mdBook lazily loads the search index when it opens the search panel.
    const panel = document.getElementById('mdbook-search-wrapper');
    const toggle = document.getElementById('mdbook-search-toggle');
    const clear = document.getElementById('docs-search-clear');
    function openSearch() {
        if (panel.classList.contains('hidden')) {
            const scrollTop = window.scrollY;
            const { selectionStart, selectionEnd, selectionDirection } = docsSearch;
            toggle.click();
            docsSearch.setSelectionRange(selectionStart, selectionEnd, selectionDirection);
            window.scrollTo({ top: scrollTop, behavior: 'instant' });
        }
    }
    docsSearch.addEventListener('focus', openSearch);
    docsSearch.addEventListener('input', openSearch);
    clear.addEventListener('click', () => {
        docsSearch.focus();
        docsSearch.value = '';
        // mdBook refreshes results and the URL on keyup.
        docsSearch.dispatchEvent(new KeyboardEvent('keyup'));
    });
    panel.addEventListener('focusout', event => {
        if (!panel.contains(event.relatedTarget) && !panel.classList.contains('hidden')) {
            toggle.click();
        }
    });
    panel.addEventListener('keydown', event => {
        if (event.key === 'Escape' && !panel.classList.contains('hidden')) {
            event.preventDefault();
            event.stopPropagation();
            docsSearch.focus({ preventScroll: true });
            toggle.click();
        }
    });
}

const currentPage = docsSidebar.querySelector('[aria-current="page"]');
if (currentPage) {
    const crumbs = document.getElementById('breadcrumbs');
    const trail = [];
    let item = currentPage.closest('.chapter-item');
    while (item) {
        trail.unshift(item.querySelector(':scope > .chapter-link-wrapper > a[href]'));
        item = item.parentElement.closest('.chapter-item');
    }
    const list = document.createElement('ol');
    const docs = document.createElement('a');
    docs.href = '/docs/';
    docs.textContent = 'Docs';
    if (currentPage.pathname !== '/docs/index.html') trail.unshift(docs);
    for (const link of trail) {
        const crumb = document.createElement('li');
        const label = link === currentPage ? document.createElement('span') : document.createElement('a');
        label.textContent = link.textContent.trim();
        if (link === currentPage) label.setAttribute('aria-current', 'page');
        else label.href = link.href;
        crumb.append(label);
        list.append(crumb);
    }
    if (list.children.length > 1) {
        crumbs.append(list);
        crumbs.hidden = false;
    }
}

function addPageContents(main) {
    const title = main.querySelector('.article-heading');
    const headings = [...main.querySelectorAll('h2[id], h3[id]')];
    if (!title || !headings.length) return;

    const toc = document.createElement('details');
    toc.className = 'page-contents';
    const summary = document.createElement('summary');
    summary.textContent = 'On this page';
    const label = document.createElement('div');
    label.className = 'page-contents-label';
    label.textContent = summary.textContent;
    const nav = document.createElement('nav');
    nav.setAttribute('aria-label', summary.textContent);
    const list = document.createElement('ul');
    const links = headings.map(heading => {
        const item = document.createElement('li');
        item.className = heading.tagName.toLowerCase();
        const link = document.createElement('a');
        link.href = '#' + encodeURIComponent(heading.id);
        link.textContent = heading.textContent.trim();
        item.append(link);
        list.append(item);
        return link;
    });
    nav.append(list);
    toc.append(summary, label, nav);

    const body = document.createElement('div');
    body.className = 'article-body';
    for (const node of [...main.childNodes]) {
        if (node !== title) body.append(node);
    }
    const rail = document.createElement('div');
    rail.className = 'page-contents-rail';
    rail.append(toc);
    main.append(rail, body);
    main.classList.add('has-page-contents');

    const wide = window.matchMedia('(min-width: 1040px)');
    const setOpen = () => { toc.open = wide.matches; };
    wide.addEventListener('change', setOpen);
    setOpen();

    let pending = false;
    let active;
    let jumped = true;
    const header = document.getElementById('mdbook-menu-bar');
    const update = () => {
        pending = false;
        const threshold = header.getBoundingClientRect().bottom + 24;
        let index = headings.findLastIndex(heading => heading.getBoundingClientRect().top <= threshold);
        const atBottom = window.scrollY > 0 && window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2;
        const hashIndex = links.findIndex(link => link.hash === location.hash);
        if (jumped && hashIndex >= 0 && hashIndex >= index) index = hashIndex;
        else if (atBottom) index = headings.length - 1;
        jumped = false;
        const next = links[index];
        if (next !== active) {
            active?.removeAttribute('aria-current');
            next?.setAttribute('aria-current', 'location');
            active = next;
        }
        if (wide.matches && active) {
            const rail = toc.getBoundingClientRect();
            const link = active.getBoundingClientRect();
            if (link.top < rail.top) toc.scrollTop += link.top - rail.top;
            else if (link.bottom > rail.bottom) toc.scrollTop += link.bottom - rail.bottom;
        }
    };
    const queueUpdate = () => {
        if (pending) return;
        pending = true;
        requestAnimationFrame(update);
    };
    window.addEventListener('scroll', queueUpdate, { passive: true });
    window.addEventListener('resize', queueUpdate);
    window.addEventListener('hashchange', () => {
        jumped = true;
        queueUpdate();
    });
    update();
}

const article = document.getElementById('main');
addPageContents(article);

function appendCodeWords(parent, text) {
    // A long segment can wrap between words without breaking a flag inside it.
    if (!/\s/.test(text)) {
        parent.append(text);
        return;
    }
    for (const part of text.match(/\s+|\S+/g)) {
        if (/^\s/.test(part)) {
            parent.append(part);
        } else {
            const word = document.createElement('span');
            word.className = 'prose-code-word';
            word.textContent = part;
            parent.append(word);
        }
    }
}

for (const code of article.querySelectorAll('code:not(pre code, table code)')) {
    const text = code.textContent;
    if (!text || code.childNodes.length !== 1 || code.firstChild.nodeType !== Node.TEXT_NODE) continue;
    const parts = text.match(/[^/]*\/+|[^/]+/g);
    const fragment = document.createDocumentFragment();
    if (parts.length === 1) {
        if (/\s/.test(text)) {
            appendCodeWords(fragment, text);
            code.replaceChildren(fragment);
        }
        continue;
    }
    for (const [index, part] of parts.entries()) {
        if (index) fragment.append(document.createElement('wbr'));
        const segment = document.createElement('span');
        segment.className = 'prose-code-part';
        appendCodeWords(segment, part);
        fragment.append(segment);
    }
    code.classList.add('prose-code-path');
    code.replaceChildren(fragment);
}

function decorateShell(code, markCommands = true) {
    const starts = new Set();
    if (markCommands) {
        for (const match of code.textContent.matchAll(/^[ \t]*(?:[A-Za-z_]\w*=\S+[ \t]+)*([\w./][\w./-]*)/gm)) {
            starts.add(match.index + match[0].length - match[1].length);
        }
    }
    let offset = 0;
    for (const node of [...code.childNodes]) {
        const text = node.textContent;
        if (node.nodeType === Node.TEXT_NODE) {
            const parts = document.createDocumentFragment();
            let end = 0;
            for (const token of text.matchAll(/[^\s]+/g)) {
                const command = starts.has(offset + token.index);
                const flag = token[0].match(/^--?[A-Za-z][\w-]*(?=$|=)/)?.[0];
                const label = command ? token[0] : flag;
                if (!label) continue;
                const span = document.createElement('span');
                span.className = command ? 'shell-command' : 'shell-flag';
                span.textContent = label;
                parts.append(text.slice(end, token.index), span);
                end = token.index + label.length;
            }
            if (end) {
                parts.append(text.slice(end));
                node.replaceWith(parts);
            }
        }
        offset += text.length;
    }
}

function formatConsole(code) {
    const commands = [];
    const fragment = document.createDocumentFragment();
    const lines = code.textContent.split('\n');
    let continued = false;
    for (const [index, line] of lines.entries()) {
        const span = document.createElement('span');
        const hasPrompt = !continued && line.startsWith('$ ');
        if (hasPrompt) {
            span.className = 'console-prompt';
            span.textContent = '$ ';
            fragment.append(span);
        }
        if (hasPrompt || continued) {
            const command = hasPrompt ? line.slice(2) : line;
            commands.push(command);
            const trailingBackslashes = command.match(/\\+$/)?.[0].length ?? 0;
            continued = trailingBackslashes % 2 === 1;
            const highlighted = document.createElement('span');
            highlighted.innerHTML = hljs.highlight('bash', command, true).value;
            decorateShell(highlighted, hasPrompt);
            fragment.append(highlighted);
        } else {
            span.className = 'console-output';
            span.textContent = line;
            fragment.append(span);
        }
        if (index < lines.length - 1) fragment.append('\n');
    }
    code.replaceChildren(fragment);
    return commands.join('\n');
}

const copyIcon = document.getElementById('docs-copy-icon');
function copyWithStatus(status, copy) {
    let copyAttempt = 0;
    let statusTimer;
    return async () => {
        const attempt = ++copyAttempt;
        clearTimeout(statusTimer);
        status.textContent = '';
        let message;
        try {
            await copy();
            message = 'Copied';
        } catch {
            message = 'Could not copy';
        }
        if (attempt !== copyAttempt) return;
        status.textContent = message;
        statusTimer = setTimeout(() => { status.textContent = ''; }, 2000);
    };
}

function addPageCopy() {
    const actions = article.querySelector('.page-actions');
    const markdown = actions?.querySelector('.view-markdown');
    if (!markdown || !navigator.clipboard) return;

    actions.append(document.getElementById('page-copy-controls').content.cloneNode(true));
    const menu = actions.querySelector('.page-actions-menu');
    const toggle = actions.querySelector('.page-actions-toggle');
    const menuCopy = menu.querySelector('.copy-page-option');
    menuCopy.after(markdown);
    function setOpen(open) {
        menu.hidden = !open;
        toggle.setAttribute('aria-expanded', String(open));
    }
    toggle.addEventListener('click', () => setOpen(menu.hidden));
    actions.addEventListener('keydown', event => {
        if (event.key === 'Escape' && !menu.hidden) {
            event.stopPropagation();
            setOpen(false);
            toggle.focus();
        }
    });
    actions.addEventListener('focusout', event => {
        if (event.relatedTarget && !actions.contains(event.relatedTarget)) setOpen(false);
    });
    document.addEventListener('click', event => {
        if (!actions.contains(event.target)) setOpen(false);
    });

    let markdownText;
    let text;
    // Fetch again after a failure so one network error does not disable copying.
    const load = () => {
        text = fetch(markdown.href).then(response => {
            if (!response.ok) throw new Error('Unable to load Markdown');
            return response.text();
        }).then(value => {
            markdownText = value;
            return value;
        });
        text.catch(() => {
            text = undefined;
        });
    };
    load();
    let preferText = false;
    const copyPage = copyWithStatus(actions.querySelector('.page-copy-status'), () => {
        if (!text) load();
        const clipboard = navigator.clipboard;
        if (!preferText && clipboard.write && typeof ClipboardItem !== 'undefined') {
            // Keep the clipboard call in the click gesture while the Markdown loads.
            const blob = text.then(value => new Blob([value], { type: 'text/plain' }));
            // A browser may reject the clipboard call before consuming the promise.
            blob.catch(() => {});
            try {
                return clipboard.write([new ClipboardItem({ 'text/plain': blob })]).catch(error => {
                    // Later clicks use writeText. Some browsers also accept it now.
                    preferText = true;
                    if (markdownText === undefined) throw error;
                    return clipboard.writeText(markdownText);
                });
            } catch {
                preferText = true;
            }
        }
        // Use the prefetched text without awaiting it so Safari sees writeText in the click.
        if (markdownText === undefined) throw new Error('Markdown is not ready to copy');
        return clipboard.writeText(markdownText);
    });
    for (const button of [actions.querySelector('.copy-page'), menuCopy]) {
        button.addEventListener('click', () => {
            setOpen(false);
            if (button === menuCopy) toggle.focus();
            copyPage();
        });
    }
}

addPageCopy();

for (const code of article.querySelectorAll('pre > code')) {
    if (code.matches('.language-bash, .language-sh')) decorateShell(code);
    const consoleCommands = code.classList.contains('language-console') ? formatConsole(code) : null;
    if (consoleCommands === '') continue;
    const pre = code.parentElement;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'copy-code';
    button.setAttribute('aria-label', 'Copy');
    button.append(copyIcon.content.cloneNode(true));
    const status = document.createElement('span');
    status.className = 'copy-status';
    status.setAttribute('role', 'status');
    const frame = document.createElement('div');
    frame.className = 'code-frame';
    pre.before(frame);
    frame.append(pre, button, status);
    button.addEventListener('click', copyWithStatus(status, () => {
        return navigator.clipboard.writeText(consoleCommands ?? code.textContent);
    }));
}
