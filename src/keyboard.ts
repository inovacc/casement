// The keyboard stays in the field a person is typing in (BUGS `B-answer-takes-the-keyboard-from-a-pin-field`).
//
// The shared panel gives the keyboard to its message box when an answer arrives and when a command has run
// (`lumi/core/web/panel/src/LumiPanel.tsx` at 30bafa6, lines 432 and 464), wherever the person is. The PIN, the platform key and the
// vault's passwords are typed in cards of the same page, so what was typed next went in clear to the message box. The library is
// correcting it (LU-59, inovacc-shared/specs pull request 102); this goes when that commit is the one Casement uses.
//
// Only a program calls `focus()`: a click on the box and the Tab key do not, so the person still reaches it as always.

/** From now on no program moves the keyboard to a message box while another field of the page has it. */
export function keepKeyboardInField(): void {
  const give = HTMLElement.prototype.focus;
  HTMLTextAreaElement.prototype.focus = function (this: HTMLTextAreaElement, options?: FocusOptions) {
    const at = this.ownerDocument.activeElement;
    if (at === this || !isTypedIn(at)) give.call(this, options);
  };
}

/** A checkbox or a button is pressed, not typed in: the box may take the keyboard from it. */
function isTypedIn(at: Element | null): boolean {
  if (at instanceof HTMLTextAreaElement) return true;
  return at instanceof HTMLInputElement && !["checkbox", "radio", "button", "submit", "reset"].includes(at.type);
}
