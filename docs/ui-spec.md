# UI specification

Status: approved for work · 24 December 2026 · Revised for Rust + iced · Updated with the spike results, 25 December 2026

Related documents: [PRD](prd.md) · [Architecture](architecture.md) · [Data model](data-model.md) · [Roadmap](roadmap.md)

## 1. Reference and limits

Our reference is Postman v12 (March 2026 and later), only from its public documentation and pictures. What we imitate: the order of the controls, the content of each area, and the behaviour. What we make ourselves: icons, colours, fonts, illustrations, and all help texts.

**The look follows candidate C**, which you chose on 24 December 2026 (K-13). Four things differ from Postman v12 on purpose **[K]**: the choices Items, Env, and History are in the left rail; each area is a separate panel on top of the ground colour; the primary button has a neutral colour; and "Save as example" moves to the `…` menu when space is tight. Pictures of all the screens are on the [design canvas](https://claude.ai/artifact/QgTErrtsQHqEcbcAGGTAfp), page "Pilihan: C". If the pictures and this document differ, this document applies.

Marks in this document:

- **[P]** seen in the official documentation or pictures of Postman v12.
- **[K]** our own choice, because there is no source, the sources contradict each other, or users complain about the behaviour of Postman.

Sizes in pixels come from the pictures of candidate C. They are not official Postman numbers.

Moving to iced does not change the arrangement of the screens. What does change because of it: HTML Preview and Visualize use a window of their own (section 7.2), the marking of variables that are not found (6.4), responses that are too large (7.1), and accessibility (13).

## 2. Window layout

```text
(● ● ●)  ‹ ›  Home            [ Search              ⌘K ]                   ⚙   header 48
┌───────┐ ╭──────────────╮ ╭────────────╮
│   ▤   │ │ [Filter] + … │ │ GET User ● │ POST Login  + ⌄    Staging ▾ {}  ‹›  tab bar 34
│ Items │ │              │ ╰────────────╯                                 {}
└───────┘ │ Collections +│ ╭────────────────────────────────────────────╮ ⓘ
    ◈     │ ▾ API        │ │ API / Users / Get user              Save ▾ │      breadcrumb 44
   Env    │   ▾ Users    │ │ [GET ▾│ {{baseUrl}}/users/:id  ] [Send ▾]  │      URL 40
          │     GET Get… │ │ Docs (Params) Auth Headers Body …  Cookies │      request tabs 40
    ◷     │     POST Ad… │ │ content of the tab                         │
 History  │              │ ╰────────────────────────────────────────────╯
          │              │            gap of 8 px, can be dragged
          │              │ ╭────────────────────────────────────────────╮
          │              │ │ (Body) Cookies Headers  200 OK  143 ms   … │      response tabs 40
          │              │ │ JSON ▾  Preview  Visualize          ⤶ ⌕ ⧉  │      format row 32
          ╰──────────────╯ ╰────────────────────────────────────────────╯
Console                                        Globals  Tools ▾   ◧ ⬓ ◨        footer 30
```

| Area | Initial width or height | Limits |
|---|---|---|
| Left rail | 64 px | Fixed, always shown |
| Sidebar | 264 px | 220–480 px, can be closed |
| Right panel | 300 px | 280–560 px, closed at first; the icon strip of 40 px is always shown |
| Work area | the remaining width | At least 480 px |
| Request : response, stacked | 60 : 40, calculated from the full height of the panels | Request at least 200 px, response at least 120 px |
| Request : response, side by side | 50 : 50 | Each at least 320 px wide; below that they are shown stacked, and the choice of the user stays stored |
| Console | 240 px | At least 120 px, at most the height of the window minus 456 px; closed at first |
| Window | 1280 × 800 | At least 960 × 600 |

**Panels and gaps.** The header, tab bar, rail, strip, and footer lie directly on the ground colour, without separator lines. The sidebar, request, response, right panel, and Console are panels with a radius of 10 px, without borders and shadows. The distance between panels, the distance to the left and right edges of the window, and the distance below the tab bar are 8 px. The sidebar, and the right panel when it pushes, start directly below the header. There is no gap above the footer.

**Dragging the dividers.** What you drag is the 8 px gap itself: between the sidebar and the work area, the request and the response, the work area and the right panel, and above the Console. While the pointer is over it, the pointer changes its shape and a handle of 36 × 4 px in the colour `border-control` appears in the middle of the gap; while it is dragged its colour is `link`. A double click restores the initial size. The rail and the strip cannot be dragged.

**Limits while dragging.** As long as the right panel pushes, the sidebar and the right panel cannot be dragged so far that the work area gets below 480 px. When the window is made smaller, only the sidebar gets narrower with it, and its width is calculated as if the right panel were closed. The right panel is not made narrower but changes to covering. While it covers, it is at most as wide as the work area minus 8 px. The stored sizes do not change.

**Width of the work area** with the sidebar open and the right panel closed: 552 px in a window of 960, 872 px in 1280, and 1,032 px in 1440. Closing the sidebar adds 272 px.

**A right panel that does not fit.** If the right panel would make the work area narrower than 480 px, the panel covers the work area and does not push it. With the initial sizes, this happens in windows narrower than 1,196 px. A panel that covers starts below the tab bar, so that the environment picker stays visible, and gets a gap of 8 px in the ground colour at its left edge. A panel that pushes uses the full height, starting directly below the header. The choice between pushing and covering is made inside the layout, from the actual width of the window, so that there is no frame with the old layout when the width of the window passes 1,196 px. Both were built in M1 and tested without a window; in a real window nobody has seen them yet.

**Rows that do not fit.** Their width is measured while the app runs, not written down as a fixed number.

- **Request tabs [K]:** those that do not fit move to the `…` menu at the right end, starting with Cookies, then the rightmost tab. The active tab is always visible. If a hidden tab has content, `…` gets a dot.
- **Body types:** the six choices stand side by side. If they do not fit next to the language and Beautify, the choices become one dropdown.
- **Response row:** "Save as example" is the first to move to the `…` menu. After that the response tabs become one dropdown **[P]**, then the network icon and the size move to `…`, and last the status shows only its number. The status and the time are always visible. In the `…` menu, the entries are called "Size: 1.1 KB" and "Network", and their details (section 7) appear while the pointer or the focus is on that entry.

**The window on macOS.** The header is also the title bar: the standard window buttons are on the left, and the content of the header starts 80 px from the left edge. In full screen this distance goes back to 12 px. The window buttons lie between 12 px and 72 px from the left edge, in the middle of the header height of 48 px. Their position is set again after the window is resized, enters or leaves full screen, or changes its theme. The empty part of the header can be used to drag the window. A double click there follows the macOS setting for title bars: zoom, minimize, or do nothing.

The area that macOS guards for dragging is the top 32 px of the window, not 40 px as first estimated. With the fix from U2, buttons in the header receive clicks in that area. The old rule stays in use until the test by hand is done: in that area nothing can be dragged and no text can be selected, and dialogs and the command palette start no higher than 48 px from the edge of the window. Two things have never been seen by a person: that the window really moves when it is dragged, and that dragging a control does not move the window with it. If this fails, the standard title bar is shown above the header, as on Windows and Linux.

The app uses one main window. Dialogs and Settings are shown inside it. The only other window is the HTML window of section 7.2.

**Position of the response** (FR-RES-08) is chosen with "Response position: Bottom / Right" in the `…` menu of the response, the command palette, and Settings. For Right there are three panels: the breadcrumb and the URL over the full width of the work area at the top, then the request tabs on the left and the response on the right. The status, time, size, network icon, and "Save as example" take a row of their own below the response tabs. The `…` menu stays at the right end of the tab row. The two rows get narrower independently: the tabs become a dropdown if their row does not fit, and the status row uses the order above without the dropdown step.

## 3. Header

Height 48 px. From the left **[P]**: Back, Forward, Home, Workspace, Search in the middle (420 × 32 px; narrows down to 240 px in a small window), Settings on the right. People, Invite, Notifications, and the avatar do not exist, because this app has no accounts.

- **Search** is a button that opens the dialog to search requests, collections, folders, and environments. Typing `>` turns it into the command palette **[P]**.
  - Without `>`, only items are shown: "Recent", then "Items". Commands are shown only after `>`.
  - As long as the field is empty and no item was ever opened, it says "Type to find a request, a folder or a collection."
  - A click outside its box closes the palette. Settings and question dialogs are not closed by a click outside them (assumption, awaiting confirmation).
- **Home** shows the same page as the work area without tabs: the items opened recently (from the list of tabs that were opened before) and the buttons to create and to import. Open tabs are not closed.
- **Back and Forward** move between the tabs that were active last.
- **Workspace** shows the name of the workspace that is open now, at most 180 px wide. Its menu: the list of workspaces with a check mark at the open one, New workspace, Rename, Delete. Rename and Delete apply to the workspace that is open now. Delete is disabled if there is only one workspace.
  - Each workspace has its own collections, environments, globals, history, cookies, OAuth tokens, and tabs. Tabs and unsaved content appear again when that workspace is opened again. The settings of the app and the layout of the window apply to all of them.
  - Switching clears the Console, the toasts, and the response on screen. Stored responses stay in History.
  - A new workspace is opened at once and is still empty.

## 4. Left sidebar

**The rail** holds three buttons **[K]**, each 64 × 52 px with the icon above the label:

| Button | Content of the sidebar |
|---|---|
| Items | Collections |
| Env | List of environments. The tooltip and the accessible name are "Environments" |
| History | Requests that were sent |

- Choosing a button only changes the content of the sidebar. The active tab and the environment in use do not change.
- Clicking the button that is active closes the sidebar. Clicking any button while the sidebar is closed opens it again. As long as it is closed, no button looks active.
- Each view remembers its own scroll position and filter text.
- Only buttons whose content exists are shown. The stages are in [roadmap section 3](roadmap.md), in the row FR-APP-01.
- Local Files (Phase 2) will become the fourth button with the label "Files". Until then it is not shown.

**Sidebar.** At the top are the filter field and the `…` menu. The filter only filters the view that is open, and matches names only. Collapsing or expanding a row while the filter has text does not change the stored state of the tree. If the row asked for with "Reveal in sidebar" or through its tab is hidden by the filter, the filter is cleared. The `…` menu in Items holds "Expand all" and "Collapse all", which are disabled as long as there is no collection. The `…` menu in Env holds "New environment" and "Globals". Items and Env also have a `+` button. Below it is the list heading with a `+` to create a new collection or environment directly.

| Row | Content from the left | While the pointer is over it |
|---|---|---|
| Collection | Arrow, name | `+` to add a request, menu |
| Folder | Arrow, folder icon, name | `+`, menu |
| Request | Method chip, name; an arrow if it has examples | Menu |
| Example | Icon, name, status code | Menu |
| Environment | Colour, name, a check mark and the text "Active" if it is active | Set active, menu |
| History | Method chip, path of the URL. The tooltip holds the full URL and the time of sending, because the host is not visible in the row | Menu |

The selected row gets a background with a radius of 8 px, 6 px away from the edge of the panel. Each level is indented by 16 px.

**Method chips** in the sidebar are 52 px wide. DELETE is shortened to DEL and OPTIONS to OPT. Other names are shown in full up to 5 letters, and longer ones are cut to 5 letters. These short forms are only for display: the tooltip, the filter, the search, and the URL box always use the full name.

Behaviour:

- A click opens a preview tab. A double click opens a permanent tab. A row that can be dragged reacts when the mouse button is released, not when it is pressed: selecting, opening, and collapsing (assumption, awaiting confirmation).
- Keyboard: up/down arrows move, right/left expand and collapse, `Space` opens a preview tab and the focus stays in the list (assumption, awaiting confirmation), `⇧F10` opens the menu of the row. To open a permanent tab with the keyboard, use "Open in new tab" in the menu of a request row, or "Keep open" in the menu of the tab for the pages of collections and folders.
- Drag to move. A line of 2 px shows the drop position, starting at the level it goes to, and a folder opens by itself after 600 ms. If the pointer leaves the list, the drop target disappears.
- `Enter` renames, `Delete` (or `Backspace` on macOS) deletes **[P]**. Deleting a collection that holds requests asks for confirmation with the number of items in it.
- A name being typed is still used if the focus moves elsewhere, for example because of a click, `Tab`, or `F6`. Only `Escape` cancels it.
- When the app is opened, the tree comes back as it was left, also if the row of the active tab is inside something collapsed. The row that hides it is then selected (assumption, awaiting confirmation). Switching to another tab still opens the way to its row.
- After deleting, a toast with Undo appears for 10 seconds. After that the command "Restore last deleted" is available in the palette, until the Trash screen exists. The tab of a deleted request stays open as an unsaved request, and Undo connects it again. Tabs of collections, folders, environments, and examples are closed; Undo opens them again with their unsaved drafts.
- If the focus is not in a text field, `⌘Z` undoes the last deletion (assumption, awaiting confirmation).
- If the original folder no longer exists, Undo puts the item at the top level of its collection, with the toast "Restored at the top of its collection, because its folder is deleted". If its collection was deleted, the toast says "Restore its collection first, then try again".
- Clicking a request does not open its list of examples **[K]**. `Shift`+click on an arrow collapses all descendants **[K]**.
- A shield icon is shown at the right end of rows that are marked as untrusted: a collection, or a folder or request that has a mark of its own. What is inside does not get another icon, although its scripts do not run either. Clicking it opens the Trust dialog for the topmost untrusted collection or folder on its path, or for the item itself if it is the only one with a mark.

| Row menu | Content |
|---|---|
| Collection | Add request, Add folder, Rename, Duplicate, Move up, Move down, Export, Review scripts, Turn scripts off (if trusted), Delete |
| Folder | Add request, Add folder, Rename, Duplicate, Move up, Move down, Move to, Delete |
| Request | Open in new tab, Rename, Duplicate, Move up, Move down, Move to, Delete |
| Example | Rename, Duplicate, Delete |
| Environment | Set active, Open in new tab, Rename, Duplicate, Export, Delete |

The `+` menu is a popover with a search field **[P]**: HTTP Request, Collection, Environment, Import.

**History** is grouped by day: Today, Yesterday, then dates **[K]**. A click opens the request in a new tab, with the breadcrumb "History / *name*" until it is saved to a collection. Save and Delete are in the row menu. Clear all and the switch Save responses are in the `…` menu of the sidebar.

## 5. Tabs of the work area

The active tab is a box in the panel colour with a radius of 8 px. Other tabs have no background, and their text uses `text-muted`.

| State | Look | Rule |
|---|---|---|
| Preview | Title in italics | Replaced by the next item that is opened |
| Permanent | Title upright | A preview tab becomes permanent after it is edited, double-clicked, or sent |
| Unsaved | A dot to the right of the title | Closing the tab brings up a question |
| Conflict | Warning icon | The same item was already changed in another tab; when saving, choose Overwrite or Save as new |
| Sending | A progress line of 2 px at the bottom edge of the tab, 8 px from both of its sides | Stays visible when you switch tabs |

- Content of a request tab: method chip and name. The chip in the tab uses the same short label as the sidebar (DEL, OPT, other names cut to 5 letters). Without that, an active tab of 140 px would have room for only one letter of the title with PROPFIND (assumption, awaiting confirmation). Tabs of collections, folders, environments, Globals, and examples use the icon of their type in place of the chip.
- The close button is shown in the active tab, and in other tabs while the pointer or the focus is on that tab. In an unsaved tab, also the active one, the dot takes the place of the close button and changes into the close button while the pointer or the focus is there. The place of the close button is part of the width of the tab; as long as neither the button nor the dot is shown, a long title uses that place. A tab with a conflict shows the warning icon next to the dot.
- The width of a tab follows its content, at most 220 px. If they do not fit, the tabs shrink down to 140 px, and then the row of tabs can be scrolled. The active tab is always scrolled into view.
- Right click: Close, Close others, Close all, Duplicate, Reveal in sidebar. A preview tab also has "Keep open", which turns it into a permanent tab. The last command opens the sidebar and chooses Items or Env according to the type of the item. For Globals and unsaved requests, that command is not shown.
- The `+` button and the arrow to the right of the tabs are always visible. The arrow opens a list of the open tabs and the 20 tabs closed most recently, with a search field. Closed tabs that still have a draft are always in that list.
- The arrow keys in the row of tabs switch tabs, and the focus stays in that row.
- Each tab remembers its scroll position and the field that had the focus last. A tab that is shown for the first time focuses the URL field (assumption, awaiting confirmation). A request created from the sidebar opens with its name ready for typing, and `Enter` goes on to the URL field.
- Menus and popovers on the page of a tab close when you leave that tab.
- A new request that is still empty gets no dot and is closed without a question, also if text was typed and then deleted again. A request that is in the trash counts as unsaved in its tab, unless it is empty.
- At the far right: the environment picker and the variables icon. The icon gets a mark if there are variables that are not found **[P]**. The environment picker is at most 160 px wide and is never hidden, because the list of environments is not visible while Items or History is open. Without a choice, it says "No environment". If the work area is below 560 px, the variables icon is hidden and its mark moves to the Variables icon in the right strip.

Question when closing: title "Save changes to *name*?", buttons **Save**, **Don't save**, **Cancel**. The initial focus is on Save. "Close all" asks one by one for each unsaved tab. While it asks, the tab in question is always the one shown.

Question on a conflict: title "Overwrite changes?", buttons **Overwrite**, **Save as new**, **Cancel**. The initial focus is on Cancel.

Closing the app (`⌘Q`, menu, Dock) does **not** ask. All tabs and their drafts come back when the app is opened again (FR-APP-04) **[K]**. The exception: as long as the banner "Changes can't be saved right now" is shown, Quit asks "Unsaved changes will be lost", with the buttons "Quit anyway" and Cancel (initial focus).

## 6. Request page

### 6.1 Top rows

1. **Breadcrumb.** Left: Collection / Folder / name of the request (click to rename). If it does not fit, the folders in the middle are the first to be replaced by `…`; the name of the request always gets at least 120 px. Right: **Save** with a menu that holds Save as **[P]**. Save is indeed one row above Send, not next to it. A request that has no collection yet opens the Save request dialog; Cancel there goes back to the tab without closing it.
2. **URL.** One box holds the method and the URL **[P]**, then **Send** with a menu that holds "Send and download" **[K]**: a normal send whose result is written to a file (FR-RES-06). The place of the file is asked for after the response arrives, and the toast "Response saved" marks the end. If the size limit is exceeded, the rest goes straight on into the same file. A response without content, such as 204, asks nothing. While sending, Send changes into Cancel with the same width and the look of a normal button, so that nothing shifts.
3. **Request tabs**, with the link **Cookies** at the right end.

A custom method is added by typing a new name in the dropdown. Its name is written in capitals and gets the note "Custom method". A text that cannot be a method shows "Not a valid method name".

URL suggestions from the history and the collections appear while typing, at most 8, with the name of their request or the word "History" on the right. A suggestion uses the URL before variables are filled in, and one Undo brings the previous text back (FR-REQ-09) **[K]**. No suggestion is selected by itself: `Enter` still sends the text that was typed, until a suggestion is marked with an arrow key. A click uses that suggestion, `Esc` closes the list. Only the URL and its parameters are replaced, not the method. After `{{`, what appears are the names of variables (section 6.4). Pasting a cURL command into the URL field replaces the whole request **[P]**, also if the field already has content. One Undo brings the previous request back (assumption, awaiting confirmation).

### 6.2 Request tabs

Their order **[P]**: **Docs · Params · Authorization · Headers · Body · Scripts · Settings**.

The active tab has the shape of a pill with the background `selection`. A dot marks tabs that have content. Headers shows a count, including automatic headers. The tab that is open first is Params **[K]**.

| Tab | Content |
|---|---|
| Docs | Description in Markdown. One that has content opens in reading mode with the link "Edit"; an empty one is an editor right away. From the editor, "Preview" goes back to reading mode. HTML is shown as text, images are shown as a link "Image: …" and are not loaded, and only `http` and `https` addresses can be clicked |
| Params | The table Query Params. The table Path Variables appears if the URL contains `:name` |
| Authorization | Dropdown of the type on the left, form on the right; if the form gets less than 380 px, it moves below the dropdown. With Inherit: "Using *Bearer Token* from *API*", with a link to its parent. The content of the form of each type is in section 9.1 |
| Headers | Table. Switch "Hide auto-generated headers" / "N hidden" |
| Body | The choices none, form-data, x-www-form-urlencoded, raw, binary, GraphQL. For raw: language dropdown and Beautify. Content above 10 MB can only be viewed, with the choice to replace it from a file. For GET, HEAD, COPY, PURGE, and UNLOCK, filling in the body in the app, or changing the method after the body was filled in, automatically turns on "Send body with this method". Every request whose body will not be sent shows the banner "This method sends no body" with the button "Send body anyway" |
| Scripts | Vertical choices on the left: Pre-request and Post-response. Editor on the right, with the menu "Script examples" at its top right. Scripts of parents that run as well are named above the editor: "From folder *X*" or "From collection *Y*". If the collection is not trusted yet, the banner "Scripts in this imported collection are off." is shown with the button Review scripts. Several scripts of the same kind in one imported item are joined into one when they are changed (assumption, awaiting confirmation) |
| Settings | The list of options from FR-REQ-08. Each option shows the value that applies and where it comes from: "From app settings", "From folder *X*", or "From collection *Y*". An option that is set in the request gets a mark, and Reset returns it to the inherited value. If its place is narrower than 640 px, the origin of the value moves below the name of the option, so that the name is not cut off. Two options for old servers are at the very bottom: "Allow TLS 1.0 and 1.1" and "Allow servers without secure renegotiation" |

For a GraphQL body, the area is split in two: Query and Variables.

### 6.3 Key-value table

One component is used in Params, Headers, form-data, urlencoded, and variables.

- Columns: checkbox (40 px), Key, Value, Description. If the table is narrower than 420 px, Description is hidden. Above the table are **Bulk Edit** and the choice of columns.
- The last row is always empty, without a checkbox. Typing there creates a new row **[P]**.
- While the pointer is over a row: a drag handle on the left, delete on the right.
- `Tab` moves between cells, `Enter` to the next row, `⌘/Ctrl+⇧+Backspace` deletes the row (can be undone with one Undo).
- **form-data:** a Text/File choice at the end of the Key cell. A file that is not found gets a warning in its cell. A file from an import that the user has never chosen shows "Choose file".
- **Exceptions.** The rows of Path Variables follow the URL, so their table has no checkboxes, empty row, delete button, Bulk Edit, or choice of columns. The table of variables has no Bulk Edit, because secret values would be visible, and its choice of columns is in the head of the Value column.
- **Automatic headers** are shown above the rows of the user with the background `surface` and the text `text-muted`. Those that can be turned off have a checkbox. Those that come from auth or cookies are locked and have a link to their source **[P]**.
- **Bulk Edit:** one line per `key:value`, split at the first colon. A disabled row starts with `//` **[K]**. Inside a key, a colon is written `\:` and a leading `//` is written `\//`. A line break is written `\n` and a backslash `\\`. File rows are shown locked above the editor. If the text does not change, the data is not written again. The description of a row whose key does not change is kept.
- **Large tables** (assumption, awaiting confirmation): above roughly 1,000 rows, only the visible rows are drawn. In U2, typing in a table of 1,000 rows that was drawn in full took a p95 of 7.8 ms with a peak of 34 ms; in a table of 100 rows the p95 was 1.09 ms.
- **Long values** (assumption, awaiting confirmation): a value of one row above 16 KiB is shown cut off, that is the first 2 KiB and then the mark "... N KB more". This also applies to masked values. The content is changed through an editor.

**All single-line text fields.** Characters that reverse the direction of text (U+202A to U+202E and U+2066 to U+2069) and line breaks are drawn as a visible substitute mark, so that a value cannot disguise the order in which it is read. Text that is being composed by an IME is drawn by the field itself. Names are shown on one line and cut at 1,024 bytes.

### 6.4 Variables in fields

| State | Look |
|---|---|
| Found | Text `link` on the background `link-soft` |
| Not found | Text `danger` on the background `danger-soft` |
| Dynamic | Same as found, with the note "new value on every send" |
| Circular reference | Text `warning` on the background `warning-soft`; the popover names the chain, for example `a → b → a` |

Path variables such as `:id` use the text `link` without a background. The part of a variable that is inside a selection uses the background `link` and the text `panel`, because the background of variables is the same as the background of selected text. In M2, before the lookup of variables exists, all variables use the text `text` on the background `selection`.

Typing `{{` opens the autocomplete with name, scope, and value. Its list never covers the line being typed or the header; in a low window the list gets shorter and can be scrolled. The popover that opens while the pointer is over a variable, or with `⌥/Alt+Enter` while the text cursor is inside it, shows the value, which can be edited, and the scope it comes from. If the variable is not found, the popover offers to create it in the environment, the collection, or the globals. Secret values are masked, with an eye button.

A right click in a text field opens a menu with Cut, Copy, Paste, and Select all. If there is selected text, the menu also holds "Set as variable…": a form below the text with name, value, place, and the checkbox "Secret". After it is saved, the selected text changes into `{{name}}`; one Undo brings it back. The form to create a variable has the same checkbox "Secret". An unsaved request has no collection, so the only places offered are the active environment and the globals.

A popover opened by the mouse does not take the focus, and closes when the mouse leaves the variable and the box. A popover opened with `⌥/Alt+Enter` puts the cursor in the value at once, and `Escape` returns the focus to the original field. Variables inside secret values of Authorization count too; only their names are read.

All this also works in the body editors (raw, GraphQL) and in Bulk Edit. The box is attached to its variable, not to the edge of the editor. The limits: "Set as variable…" replaces the selected text in one Undo step, and names are offered only on the line being typed. In the Docs editor nothing is offered, because its content is not sent.

## 7. Response

**First row.** Left: Body, Cookies (count), Headers (count), Test Results (passed/total, or 0 if no test ran). Right: status, time, size, network icon, Save as example, `…` menu (Save to file, Response position, Clear). If space is tight, Save as example becomes the first entry in the `…` menu (section 2). The command is always in the command palette.

| Hovered | Content of the popover |
|---|---|
| Status | Name of the status and a short explanation |
| Time | Bar chart of the stages: Prepare, Socket, DNS, TCP, TLS, Waiting, Download, Process |
| Size | Headers and body, for the request and the response; compressed and original size |
| Network | HTTP version, local and remote address, TLS protocol, cipher, certificate |

**Second row (Body).** Left: format dropdown, Preview, Visualize. Right: wrap, filter, find, copy. The trio Pretty/Raw/Preview no longer exists **[P]**. For images, Preview is shown in this panel. For HTML, Preview and Visualize open a window of their own (section 7.2).

- **Find** opens at the top right of the content: match case, whole word, regex, number of results, next, previous. The number is written "3 of 1,234", "100,000+" if it reaches the limit, "Searching", "No results", or "Not valid" for a wrong regex. `Enter` or the down arrow goes forward, `Shift`+`Enter` or the up arrow goes back, `Escape` closes it and returns the focus to the content. In the hex and Base64 views there is only the choice to match case.
- If the chosen format does not fit the content, the text is shown as it is, with one line above it: "Shown as received: *reason, line, and column*".
- **Filter** takes JSONPath (FR-RES-05) and exists only for the JSON format, up to 20 MB. Its field opens above the content. What is found is shown as one JSON list a moment after the user stops typing, or at once with `Enter`, with the number on the right ("2 results"). A dot on the button marks that only a part of the content is shown. The wrong part is underlined, with the reason below the field, and the last result stays on screen. Find and Copy work on the result of the filter. The filter stays in use for the next responses in the same tab. `Escape` or `✕` closes the filter and shows the whole body again.
- **Test Results** can be filtered: All, Passed, Skipped, Failed. Failed ones are shown at the top, 200 rows per page. Skipped tests are not counted in the passed/total number (assumption, awaiting confirmation). Running tests again without sending the request follows in Phase 2 (FR-SCR-07).
- **Copying.** Text in Body can be selected with the mouse. In the tables of Headers and Cookies and in Test Results, text cannot be selected in part; its values are copied with the button in the row or a right click.
- **SSE (FR-RES-10):** the content of Body changes into a list of messages, newest at the top. The Cancel button is labelled Stop.
  - The row above the list shows the state of the connection ("Connected", "Connection closed", "Connection closed by you", "Connection lost", or "Paused") and the number of messages.
  - One row holds the time of arrival, the name of the event ("message" if it has no name), and the data. Clicking a row, or choosing it with the arrow keys, opens its content below the list together with its id, retry, and time. JSON is formatted. `Escape` or `✕` closes it.
  - The list keeps the latest 10,000 messages, at most 20 MB. Older ones are still in the text of the response.
  - After the connection is closed, the button "Messages" switches between the list and the received text. An SSE response from History is also opened as a list, without times.
  - Tests run only after the server closes the connection. If the user presses Stop, the tests do not run and Test Results says "Tests did not run: you closed the connection".

### 7.1 States of the response panel

| State | Content |
|---|---|
| Never sent yet | "Send a request to see the response here", and the shortcut of Send |
| Sending | Running time. Send changes into Cancel immediately |
| Cancelled | "Request cancelled" and its time. The old response does not come back |
| SSE without messages | "Waiting for messages" while connected, "No message arrived" afterwards |
| SSE stopped | The messages received so far stay on screen, with the state "Connection closed by you" above the list |
| Skipped by a script | "Request skipped by a pre-request script", name of the script, link to the Console |
| Could not be sent | Title "Could not send request", cause, suggestion, link to the Console. A proxy error has the button "Proxy settings" and a client certificate error has the button "Certificate settings", which open that page of Settings |
| Certificate not valid | As above, plus "Turn off SSL verification for this request" |
| Body too large | The status, the headers, and the part received so far are shown, with the banner "Showing the first 50 MB". The buttons "Load more" and "Save full response" continue the same response. If the server has already closed the connection, the buttons become "Send again with a higher limit" and "Send again and save", with a note that the request is sent again. Test Results says "Tests run after the full response is loaded", or "Tests did not run: the response is incomplete" if the connection is already closed, or "Tests did not run: the response is too large for scripts". As long as the body is not complete, the `…` menu shows "Save full response" instead of "Save to file", and "Save as example" says that the body is cut off |
| Empty body | "This response has no body" |
| Scripts not run | Banner above the result: "Scripts in this imported collection are off. This request was sent without them.", button Review scripts |
| Scripts not available | Banner "Scripts can't run on this system", its cause, link to the Console. Appears if the isolation of scripts is not available yet or could not be proven |
| Attachment missing | Banner with the names of the files that were not sent |
| Script failed | Test Results shows the error and the line number. The response stays on screen |

A request that could not be sent and a test that failed are two different things and must not use the same look.

**Texts for the script limits.** The texts below come from the test code of U1 and are used in M5. Their capitals and wording are tidied up at that point. *N* is the number of the limit ([architecture section 5.2](architecture.md)).

- Console: "*N* log entries dropped", if the log of one send exceeds the limit. The script keeps running.
- Console: one warning per locale method per script, for example "Date.toLocaleString() has no locale support here, so its result can differ from Postman's".
- Test Results: "The script ran longer than the time limit in Settings and was stopped", "the script used too much memory", "sandbox not responding", or "the script process ended".
- Test Results, if a limit per send is exceeded: "more than *N* test results in one script", "more than *N* requests in one script", "more than *N* variables changed in one script", "variable changes above *N* MB in one script", "more than *N* cookie or vault calls in one script", or "more than *N* MB of results and requests in one script".
- Features that are not supported: "pm.vault is not supported yet", "pm.execution.runRequest is not supported", and "pm.datasets is not supported".

**Shape of a banner.** A banner inside a panel does not touch the edges of the panel: side distance 12 px, radius 8 px, background `warning-soft` or `danger-soft`, with an icon on the left and buttons on the right.

### 7.2 HTML window

HTML Preview (FR-RES-11) and Visualize (FR-SCR-06) open in a separate window **[K]**. In Postman both are inside the panel.

- The button "Preview" is shown if the response is HTML according to `Content-Type`. Without that header, the content must start with `<!doctype html` or `<html`. "Visualize" is shown if a script calls `pm.visualizer.set`, also if the response has no body. Both have the tooltip "Opens in a separate window", and the background `surface` as long as their window is open.
- One window per request tab, with the title "Preview: *name of the request*" or "Visualization: *name of the request*". Pressing its button again brings that window to the front. The other button replaces the content of the same window.
- After the request is sent again, the content of the window is updated too, and the window stays where it is. If the new response has no content for that window, its page is replaced by "The new response is not HTML." or "The scripts of the new response made no visualization."
- The window closes together with its tab, workspace, or app, and when its response is cleared with "Clear response".
- Banner above the content: "Scripts and network access are blocked" for Preview, and "Network access is blocked" for Visualize. If the page loads libraries with `<script src>`, the banner names them: "Not loaded: cdn.example.com/chart.js and 2 more". A thin line separates the banner from the page, so that the page cannot imitate it.
- A template with an error: the window shows "The template of the visualization has an error:" and the message.
- A page above 20 MB is not opened, with the toast "This page is too large to show. The limit is 20 MB."
- If the window cannot be opened or stops by itself: the toast "The preview window could not open" or "The preview window stopped", with the reason in the Console.
- Initial size 900 × 640, at least 360 × 240. Shortcuts inside it: `⌘C`, `⌘A`, `⌘W`, `⌘M`. `⌘Q` closes only that window.
- On systems that do not have this window yet (Windows and Linux), the two buttons are not shown.

## 8. Other pages

Collection, Folder, Environment, Globals, and Home are each one panel that fills the whole area below the tab bar. Example uses two panels, like a request.

| Page | Content |
|---|---|
| Collection | Tabs Overview, Authorization, Scripts, Variables **[P]**. A description of one line is typed in a field. A description of several lines is shown in reading mode like the Docs tab, with "Edit" and "Preview"; `Enter` in the field turns it into an editor. Folder is the same. Runs follows in Phase 2 |
| Folder | Overview, Authorization, Scripts **[K]** (there is no official picture of it) |
| Environment, Globals | Title row: colour box (eight colours to choose from, no colour, or "Custom…" with six hexadecimal digits), name, and the mark "Active" right next to it. An environment that is not in use shows the link "Set active". Table of Variable and Value with checkboxes. Description and Shared value through the column menu. Saved automatically, without a Save button **[P]**. At the right end are the text "Saved automatically" and the `…` menu (Duplicate, Delete). Globals has no colour, menu, or "Reveal in sidebar", and its name cannot be changed. The empty last row says "Add variable" |
| Example | A copy of the request at the top (Params, Authorization, Headers, Body, without Send), the response, which can be edited, below: status code, status text, Body, and Headers |

**Saving.** The pages Collection, Folder, and Example use the same breadcrumb as a request: the Save button, the unsaved dot, and the question when closing. The exception is the Variables tab, which is saved automatically and does not affect the dot.

**Inherited settings.** If an imported folder or collection brings request settings, for example SSL verification turned off, the Overview tab shows them under the heading "Settings from the import" with the link "Clear these settings".

**Rows of variables.** While the pointer or the focus is on a row, "Mark as secret" is available in the Variable cell, and Share value, Reset to shared value, and Delete in the Value cell. A value that a script removed is shown as "unset on this computer" with a Restore button. This applies to environments, globals, and collection variables.

**The Value column** shows the local value. If there is only a shared value, that value is shown with the note "Shared" at the right end of the cell. A variable created by a script gets the note "Added by script", and a secret variable gets the badge "Secret" in the Variable cell. Above the table it says "Values stay on this computer. Exports include only shared values." The action **Share value** moves the local value to the shared value. If the variable is secret, the dialog "Share this secret?" asks first.

## 9. Dialogs and panels

| Part | Content |
|---|---|
| Import | Paste field (cURL or JSON), an area to drop a file or folder, a summary of what will be created, warnings. After a file is chosen or content is pasted, the paste field and the drop area are replaced by a card with the name, type, and number of items in it, with the link "Choose another file". Warnings are shown under the heading "Check before you import". The buttons are Cancel and "Import collection", or "Import" for other types and for folders. For a folder, each file has its own checkbox and its own result of the check. If the name already exists: "Create a copy" (initial) or "Replace existing"; for globals "Merge" (initial) or "Replace". Then a toast with Undo, for every import. Dropped files are accepted only while this dialog is open. A damaged file shows an error with its line and column. Warnings are always inside this dialog, not in a second dialog **[K]** |
| Save request | Name, description, tree of collections and folders with a search field, New collection, New folder |
| Export | "What to export" (filled in if opened from a sidebar row), location, summary of the local values that are not included, and two separate things: the checkbox "Include secret values" for variables (off at first), and a warning that lists the secrets in Authorization and in examples (cookies, `Set-Cookie`, the `Authorization` header) with their locations, with the choices "Export with values", "Clear these values", and Cancel |
| Trust | List of scripts with their locations, the buttons "Trust and enable scripts" and "Keep scripts off". Also appears after an untrusted item with scripts is moved or saved to a trusted collection. The move has already happened and the item keeps its mark, so closing the dialog does not turn anything on (assumption, awaiting confirmation) |
| Cookies | List by domain, add, change, delete. The link "Domains for scripts" opens the list of domains whose cookies scripts may read and change |
| Get new access token | Opened with the button in the OAuth 2.0 form. States: waiting for the browser (Cancel, Copy URL), timed out after 5 minutes, failed with the error from the server, token received (Use token). "Use token" stores the token under the name in the form. If the form already uses a token with the same name, that token is replaced. An answer of the browser with a wrong `state` is rejected and mentioned in the dialog, and the right answer is still waited for |
| Manage tokens | Opened with the choice "Use" in the OAuth 2.0 form. Each row: name, remaining lifetime, type, and scope, with the buttons Copy token and Delete. Delete asks first, because requests that use the token will be sent without a token |
| Switching the workspace | Asks only if a request is still running: "Stop requests?", with Cancel and "Stop and switch". If changes cannot be saved, the workspace does not switch and a toast says "Changes can't be saved right now, so this workspace stays open" |
| Deleting a workspace | "Delete workspace?" with the number of collections, requests, environments, history entries, and unsaved changes, and "This can't be undone." After that the workspace next to it opens |
| Settings | Dialog: General, Themes, Shortcuts, Data, Certificates, Proxy, About. Its content is in section 9.1 |
| Console | A panel above the footer, as wide as the window: number of errors, filter, Clear, copy, close. Script logs are shown between the requests; requests from `pm.sendRequest` and token requests get the notes "script" and "OAuth 2.0". `console.clear()` in a script removes only script logs, not requests and errors (assumption, awaiting confirmation). A request row can be opened to see the raw content; for HTTP/2 this is a list of fields. A body above 256 KB is cut with the note "Showing the first 256 KB". Secrets are masked until the button "Show secret values" in that row is pressed; copying follows what is visible |
| Secrets locked | Banner above the tab bar: "Secrets are locked", its cause, and the button Retry |
| Key of the secrets lost | Banner "Secrets can't be recovered", the buttons Retry and "Reset secrets". After the reset, fields whose value is lost say "Can't be read, enter it again" |
| Saving fails | Banner "Changes can't be saved right now", its cause, and the button "Try again" |
| Tabs held back after failing to open twice | Banner "Your tabs were not opened again", the explanation "The last two starts failed. Nothing is lost.", the button "Show tabs", which opens the list of tabs. Can be closed |

**App-level banners** (the last four rows) are as wide as the work area, with a radius of 10 px and a distance of 8 px to the tab bar. One banner is 40 px high, or more if its text has two lines. Its height is fixed, so each line of text must fit in a work area 480 px wide. If there are several, those in the colour `danger` are at the top, with a distance of 8 px. If space runs short, the Console shrinks to 120 px, then the response to 96 px. If that is still not enough, for example with two banners in a window 600 px high, the Console is closed temporarily without changing the stored state.

**Floating layers.** The rule "without borders and shadows" is only for panels. Behind a dialog there is a black backdrop of 45% (dark theme 60%). Popovers, menus, autocomplete, and toasts have a border `line`, so that they stay visible on a panel of the same colour. All of them have a shadow of 0/8/24 px, black 20% (dark theme 55%).

**Toasts** (assumption, awaiting confirmation). A toast without a button is shown for 5 seconds. A toast with a button, for example Undo, is shown for 10 seconds. Its time stops while the pointer is over the toast or the focus is inside it. At most 3 toasts are shown at the same time, and a toast that has a button is never pushed out by a toast without a button. While a dialog is open, toasts from before it are hidden, because in a small window they cover the buttons of the dialog. After the dialog is closed, those toasts are shown again for their full time. New toasts are still shown above the dialog. The command palette does not hide toasts.

**Right panel.** Order of the icons in the strip from the top: Code, Variables, Info. An icon appears only once its content exists. Variables lists the variables used by the request in the active tab, with their values and where they come from; those that are not found are at the top. If the work area is narrower than 560 px, the variables icon in the tab bar is hidden and its mark moves to the strip. Clicking the active icon closes its panel.

- **Info** (M1): Type, Name, State, Location, Created, Last saved, and ID with the button "Copy ID" (toast "ID copied"). The location of a collection is "Top level". Times are written like `25 Dec 2026, 14:03`, in the time zone of the computer (assumption, awaiting confirmation).
- **Variables** (M3, FR-VAR-02): the variables used by the active request with their values and scopes. Those that are not found are shown at the very top.
- **Code** (M4, FR-GEN-01).

Code holds the choice of language, options, the switch "Show secret values", and Copy. Copy copies exactly what is visible, and says so if there are masked values.

**Footer:** Console on the left. Globals, Tools (Cookies, Import, Export), and three layout buttons on the right: sidebar, bottom panel (Console), and right panel. A button whose panel is open gets a background in the panel colour. The button of the right panel opens the content used last, or the topmost icon in the strip if there is none yet. The rail and the strip are not closed with it. Vault, Runner, and Trash appear once their features exist. No menu is shown in a disabled state.

### 9.1 Content of the forms

| Form | Content |
|---|---|
| Settings: General | Timeout, maximum response size, HTTP version, SSL verification, follow redirects and their limit, encode URL, cookie jar, two options for old servers, script time limit (100 to 600,000 ms, never without a limit), position of the response, working folder |
| Settings: Themes | Light, Dark, or System |
| Settings: Shortcuts | List of commands and their shortcuts, with a search field and Reset all. A click or `Enter` on a row says "Press the new keys"; the combination pressed next becomes its shortcut. `Escape` cancels and `Backspace` removes the shortcut ("None"). A row that was changed has a button to go back to the default. The whole list is one `Tab` stop, and the arrow keys move between the rows. What is refused is explained below its row (section 11) |
| New workspace, Rename workspace | Name |
| Settings: About | Name, version, and the list of third-party licences (NFR-08) with a search field. A click or `Enter` on a row shows the text of its licence and a link to its origin. The command About opens this page |
| Settings: Data | Store responses in the history, number of history entries, location of the data, clear the history |
| Settings: Proxy | System, Manual, or None. Checkbox "Also use proxy environment variables", off at first. Manual: type (HTTP, HTTPS, SOCKS4, SOCKS5), host, port, username, password, list of exceptions. Each field is saved when its focus moves away, with `Enter`, and when the dialog is closed; an invalid one goes back to its last value. A full proxy address pasted into Host is split over all the fields. A stored password is never shown, only "Saved" with the link Remove. As long as the host is empty, it shows "Requests can't be sent until the proxy has a host" |
| Settings: Certificates | Additional CA file. List of client certificates, each row with a switch, Edit, and Remove; Remove asks first, because its passphrase is lost with it. Form: host (`*.example.com` is allowed, pasting it as a URL is allowed), port (443 if empty), CRT and KEY or PFX, passphrase. Files are chosen only with the file dialog. `Escape` closes the form first, and only then the dialog |
| API Key | Key, Value, Add to (Header or Query Params) |
| Basic | Username, Password |
| Bearer | Token |
| JWT Bearer | Algorithm, Secret or Private key, Secret is Base64, Payload, Headers, Add to, Prefix |
| OAuth 2.0 | Section "Current token": Use (a stored token or "Typed below", with its remaining lifetime and "Manage tokens…"; this row appears only if there is a stored token), Token (only for "Typed below"), Prefix, Add to. Section "New token": Token name, Grant type, Callback URL `http://127.0.0.1:{port}` with a fixed port, or a random port if none is written (the login always goes through the system browser), Auth URL, Access token URL, Refresh token URL, Client ID, Client secret, Code challenge method, Code verifier, Username and Password (Password grant), Scope, State, Client authentication. Fields that the chosen grant does not use are hidden |
| Other types from an import | "This auth type can't be edited here yet", its content is read-only. Digest, AWS Signature, OAuth 1.0, NTLM, Hawk, ASAP, and EdgeGrid can be sent (FR-AUTH-05). For an unknown type, Send shows an error that names it |

## 10. Empty states

| Place | Text | Actions |
|---|---|---|
| Collections | "No collections yet" | New collection, Import |
| Empty collection | "This collection is empty" | Add request, Add folder |
| Env | "No environments yet" | New environment; also available in the menu of the environment picker |
| History | "Requests you send show up here" | none |
| Work area without tabs, no item ever opened | "Send your first request" and "Everything stays on this computer. You don't need an account." | Three cards: New request, Import, New collection |
| Work area without tabs, items opened before | "Recent": at most 8 rows, from the open tabs and then the tabs closed most recently | New request, Import, New collection |
| Empty search result | "Nothing matches *word*"; in the list of commands "No command matches *word*" | Clear search |

## 11. Keyboard shortcuts

| Command | macOS | Windows/Linux | Source |
|---|---|---|---|
| Send | ⌘ Enter | Ctrl Enter | [K], same as the old Postman documentation |
| Save / Save as | ⌘ S / ⌘ ⇧ S | Ctrl S / Ctrl Shift S | [K], same |
| New tab / close tab | ⌘ T / ⌘ W | Ctrl T / Ctrl W | [P] / [K] |
| Reopen closed tab | ⌘ ⇧ T | Ctrl Shift T | [K] |
| Undo / Redo | ⌘ Z / ⌘ ⇧ Z | Ctrl Z / Ctrl Y | [K], usual on the operating system |
| Search tabs | ⌘ ⇧ A | Ctrl Shift A | [P] |
| Search | ⌘ K | Ctrl K | [P] |
| Command palette | ⌘ ⇧ P | Ctrl Shift P | [P] |
| Sidebar | ⌘ \ | Ctrl \ | [K] |
| Console | ⌘ ⌥ C | Ctrl Shift Y | [P] on macOS, opens a separate window in Postman; [K] on the others |
| Beautify | ⌘ ⌥ B | Shift Alt F | [P] on macOS; [K] on the others |
| Find in the response or editor that has the focus | ⌘ F | Ctrl F | [P] |
| Next / previous area | F6 / ⇧ F6 | F6 / Shift F6 | [K] |
| Next / previous tab | ⌃ Tab / ⌃ ⇧ Tab | Ctrl Tab / Ctrl Shift Tab | [K] |
| Go to the URL field | ⌘ L | Ctrl L | [K] |
| Settings | ⌘ , | Ctrl , | [P] |

All commands come from one list (`id`, title, default shortcut, condition for being enabled) that is used by the menus, the palette, the tooltips, and the Shortcuts screen.

- **Changing shortcuts (FR-APP-07).** A change takes effect at once in the menus, tooltips, palette, and Search field. What is refused:
  - keys that another command uses: "⌘S is already used by "Save"";
  - keys that type a letter: "Hold ⌘ or ⌃ with the key, or use F1 to F12";
  - keys that belong to macOS, namely Hide, Hide Others, Minimize, and Full Screen: "⌘H belongs to the system";
  - `Ctrl+Alt` on Windows and Linux.
  - Cut, Copy, Paste, and Select All cannot be changed, because text fields always use those keys.
- While the app waits for new keys, no command runs, not from the macOS menu either.
- The shortcuts of the app are checked before text fields and editors receive the keys. Without this, iced types the letter "k" when ⌘ K is pressed inside a field, and ⌘ Enter adds a line.
- Copy, paste, cut, and undo always apply to the field that has the focus, also when chosen from the Edit menu of macOS.
- **The macOS menu** holds App (About, Settings, Quit), File, Edit, View, and Window. Each entry that runs a command is our own and sends a command from the same list. Entries of the system are used as they are: Services, Hide, Hide Others, Show All, Toggle Full Screen, Minimize, Zoom, and Bring All to Front. macOS handles the shortcuts that are in the menu before iced sees them, so such a command runs only once, from the menu.
- While keys are held down, only Undo, Redo, and Paste repeat. Other commands run once: holding `⌘ Enter` sends only one time.
- While `⌘` is held down, no letter is typed, also for combinations that are not commands.
- Commands that are in the list but not in the table above: New Collection, Import…, Save as Example, Restore Last Deleted, Toggle Right Panel, Response Position: Bottom / Right, About, and Quit. Quit uses `⌘ Q` on macOS and `Ctrl Q` on Windows and Linux; the second one is an assumption and awaits confirmation. The others have no default shortcut.
- In M1, the shortcuts of Send, find in the response, Beautify, and Console are already caught so that they do not type a letter, but their menu entries are shown disabled. The commands that are still disabled in M1 become active in the following milestones, according to [roadmap section 3](roadmap.md): Send, find in the response, Console, "Show History", and Response Position: Bottom / Right in M2; Save as Example, Restore Last Deleted, and "Show Environments" in M3; Import… in M4; About in M6; Beautify together with FR-REQ-06, after M6.
- On Windows and Linux there is no native menu. All commands are available through shortcuts and the palette. A menu inside the window is to be decided before a release there.
- `F6` moves in this order: header, banners if there are any, rail, sidebar, tab bar, request, response, right panel or strip, Console, footer. Closed ones are skipped. The focus returns to the element that was used last in that area. Banners here are the app-level banners; if there are several, all of them are one area. In the Right position, the panel with the breadcrumb and the URL belongs to the request area. The one-panel pages of section 8 take the place of the request in the order.
- There are three commands without a default shortcut: "Show Items", "Show Environments", and "Show History". All three open the sidebar if it is closed and move the focus to its list.
- `F6` also works from inside an editor, so that keyboard users are not trapped by `Tab`.
- On Windows and Linux, `Ctrl+Alt` is not used, because it is the same as `AltGr`, which types characters in some keyboard layouts.

## 12. Design tokens

This palette is our own and uses no orange on purpose.

| Token | Light | Dark | Used for |
|---|---|---|---|
| `ground` | `#E7E9EC` | `#0D0F12` | Window, header, tab bar, rail, strip, footer |
| `panel` | `#FFFFFF` | `#1A1D22` | Panels, active tab, active rail button, fields |
| `surface` | `#F3F4F6` | `#23272D` | Table heads, code blocks, the row under the pointer |
| `selection` | `#E9EBEE` | `#2D3239` | Selected row, active pill |
| `hover-ground` | `#DADDE2` | `#181B20` | Tabs and rail buttons under the pointer |
| `line` | `#E2E5E9` | `#2F343B` | Table lines and lines between rows |
| `border-control` | `#7C828C` | `#727984` | Borders of fields and normal buttons |
| `text` | `#17191D` | `#ECEEF1` | Main text |
| `text-muted` | `#555B65` | `#A9AFB9` | Secondary text |
| `primary` | `#17191D` | `#ECEEF1` | Send, primary button of a dialog, checked checkboxes |
| `on-primary` | `#FFFFFF` | `#14171C` | Text on top of `primary` |
| `link` | `#1D56B3` | `#8AB4F8` | Links, variables, focus ring, progress line, drop line, status 3xx |
| `link-soft` | `#E3ECFA` | `#26354C` | Background of variables and of selected text |
| `success`, `success-soft` | `#1A6B3C`, `#E2F1E7` | `#74CE95`, `#1F3728` | Status 2xx, passed tests |
| `warning`, `warning-soft` | `#855000`, `#FAEFD9` | `#E3B261`, `#3A3221` | Status 4xx, warnings |
| `danger`, `danger-soft` | `#B3261E`, `#FAE6E4` | `#F39189`, `#402827` | Status 5xx, errors |

Method chips, written as text and then background:

| Method | Light | Dark |
|---|---|---|
| GET | `#1A6B3C`, `#E2F1E7` | `#74CE95`, `#1F3728` |
| POST | `#855000`, `#FAEFD9` | `#E3B261`, `#3A3221` |
| PUT | `#1D56B3`, `#E3ECFA` | `#8AB4F8`, `#26354C` |
| PATCH | `#6B3FA0`, `#EFE8F9` | `#C6A2F2`, `#33283F` |
| DELETE | `#B3261E`, `#FAE6E4` | `#F39189`, `#402827` |
| HEAD | `#0B6E6E`, `#DDEEEE` | `#4FC3BD`, `#1E3839` |
| OPTIONS | `#A02C6D`, `#F9E6F0` | `#F08DBB`, `#402637` |
| Other | `#555B65`, `#E9EBEE` | `#A9AFB9`, `#2D3239` |

In a selected row and in a tab that is not active, the background of the chip becomes `panel`.

- **Primary button** (`primary`): at most one per panel or dialog. Other buttons have the background `panel` with a border `border-control`.
- **Contrast.** Text is at least 4.5:1 against every background it is used on. The lowest value in this palette is 5.0:1, which is `text-muted` on `hover-ground` in the light theme. `border-control` is at least 3:1 on `ground`, `panel`, and `surface`, but not on `selection` and `hover-ground`. That is why the rename field in a selected row uses the background `panel` and the focus ring. All these pairs are checked by an automated test.
- **Fonts:** Inter for the UI (weights 400, 500, 600, and italic for preview tabs) and JetBrains Mono NL for code. Both have the OFL licence and are included in the app. The NL variant is used because iced cannot turn off ligatures, which change the look of `!=` and `=>`.
- **Text sizes:** 13 px for content and controls, 12 px for small text and code (code line height 21 px), 16 px for page titles. 11 px only for rail labels, method chips, badges, list headings, table heads, counts, the shortcut in the Search box, and short notes at the end of a row.
- **Heights:** sidebar row 30 px, table row 34 px (its head 32 px), controls 32 px, URL box and Send 40 px, tab 34 px, pill 28 px, icon button 28 px. Buttons in the footer are 22 px with a radius of 4 px, because the footer itself is only 30 px high.
- **Radius:** dialog 12 px; panels and app-level banners 10 px; controls, tables, sidebar rows, tabs, rail buttons, banners inside a panel, popovers, menus and toasts 8 px; pills 14 px; chips 4 px.
- **Code colours** in the editor and Body: key `link`, string `success`, number `warning`, keyword `#6B3FA0` (light) or `#C6A2F2` (dark), comments and line numbers `text-muted`, everything else `text`. Header names in the Console use `text-muted`, so that they do not look like links.
- **Distance to the corners of a panel.** Coloured content, for example a selected row, a search highlight and the scrollbar, stays at least 4 px away from the edge of the panel. iced cannot clip content along rounded corners (architecture section 4.2).
- **Icons:** Lucide (ISC), made into one font that holds only the icons in use.
- **Colouring in the editor:** lines above 5,000 bytes and content above 2 MB are not coloured. After a long jump, the colours can appear some frames later, because the colouring work is limited to 4 ms per frame.
- **Fallback fonts:** on macOS, letters that are not in Inter and JetBrains Mono NL are drawn with system fonts, so no fallback font is included. In U2, Chinese, Japanese, Korean, Arabic, Hebrew, Thai, and Hindi letters and emoji were all shown. Some symbols, for example the heart and the warning sign, are shown in one colour. Windows and Linux are not checked yet.
- The colours of environments are chosen by the user and are used only as a marker, never as the only difference.

## 13. Accessibility

- All flows in PRD sections 5.2 to 5.6 can be completed without a mouse.
- Everything that appears while the pointer is over something also appears on focus. Status, time, size, and network are buttons.
- The focus ring of 2 px in the colour `link` is always visible while the keyboard is used. On the `primary` button and on checkboxes, the ring is outside their edge with a gap of 2 px, because blue on black is hard to see. Around them at least 4 px of empty space is left, also from the edge of a scroll area, because a scroll area cuts off a ring that goes beyond its bounds. Send and its menu are one focus stop with one ring: `Enter` sends, the down arrow opens the menu. On other parts, the ring is on the inside of their edge, because rows and buttons are close to each other.
- The rail and the strip are one `Tab` stop each. The up/down arrows move, `Enter` or `Space` chooses. The arrows alone do not change the content of the sidebar.
- The size of panels can only be changed with the mouse. Every panel can be opened and closed with the keyboard.
- The arrow keys in the sidebar, tabs, and key-value tables follow the ARIA keyboard patterns for `tree`, `tablist`, and `grid`.
- Status, method, and test results always have text, not only colour. The active tab, pill, and rail button also differ in text colour and weight, because the difference between their backgrounds is slight.
- Animations are turned off if the system asks for reduced motion. iced does not read this, so the app reads it itself.
- Dragging always has an equivalent in a menu: Move up, Move down, Move to.
- A menu opened with the keyboard marks its first entry at once, or the entry that is checked. Typing letters jumps to the matching entry, and a space in the middle of a word counts too. In a group of choices (radio), the arrows move the focus, and `Space` or `Enter` chooses (assumption, awaiting confirmation).

**Limits of iced** that users will notice:

- Screen readers such as VoiceOver cannot read the content of the app (NFR-07).
- Holding a key to choose an accented letter on macOS does not work. Combinations such as `⌥ E` still do.
- Arabic and Hebrew text is shown, but editing it is not comfortable, because the arrow keys move in storage order, not in display order. The cursor position, selection, and clicks in such text are already correct (U2).
- macOS dictation and the Emoji & Symbols panel cannot insert text. The cause is in winit 0.30, which accepts such text only if there is text being composed. The Edit menu entries for the two are not shown.

## 14. What is still uncertain about Postman v12

The following was not found in public sources, so it uses our own choice: the shortcuts of Send, Save, close tab, and sidebar; how Bulk Edit marks disabled rows; the arrangement of the folder page; the arrangement of the Import dialog; the look while sending; the rule for closing the app with drafts; the grouping of History; the content of the Send menu; the response panel before the first send; the look of a response that is too large; and the width at which the tabs change into a dropdown.

For this list, tell us the behaviour you want. Do not check the Postman app to answer it (K-09).

## 15. Main sources

- [Navigation in Postman v12](https://learning.postman.com/docs/getting-started/basics/navigating-postman/)
- [Workspace diagram v12](https://assets.postman.com/postman-docs/v12/workspace-diagram-02-28-26-v2.png) and [example request v12](https://assets.postman.com/postman-docs/v12/echo-request.png)
- [Responses](https://learning.postman.com/docs/use/send-requests/response-data/responses), [headers](https://learning.postman.com/docs/use/send-requests/create-requests/headers), [variables](https://learning.postman.com/docs/use/send-requests/variables/use-variables)
