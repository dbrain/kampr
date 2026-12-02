package dev.kampr.shared.platform

// Compose's web field is a contenteditable holding one text node, and a browser has no caret
// position after a line break that ends one: the caret goes back to before it, and the next word
// and the next backspace land on the line above. One break more, which Compose never reads, gives
// the last line a place. It stays inside the text node because Compose takes the browser's offsets
// as offsets in that node, and it is written with Compose's text rather than after it because
// Compose places the caret straight away. On the prototype, because a focus that moves inside
// Compose's shadow root is never told to the document.
fun keepTrailingBreaks() {
    js(
        """
        (function () {
            if (Object.prototype.hasOwnProperty.call(HTMLElement.prototype, 'textContent')) return;
            var text = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent');
            Object.defineProperty(HTMLElement.prototype, 'textContent', {
                configurable: true,
                enumerable: true,
                get: text.get,
                set: function (value) {
                    var ends = this.classList.contains('compose-backing-field') && /\n$/.test(value);
                    text.set.call(this, ends ? value + '\n' : value);
                }
            });
        })()
        """,
    )
}
