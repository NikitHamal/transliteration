package np.com.nepalikeyboard.ime

import android.os.SystemClock
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import np.com.nepalikeyboard.engine.PhoneticEngine
import np.com.nepalikeyboard.engine.unicode.Devanagari
import np.com.nepalikeyboard.engine.unicode.Graphemes

/** What the IME service exposes to the controller. */
interface ImeHost {
    /** Current connection of the focused editor, or null while none is focused. */
    val inputConnection: InputConnection?

    val editorDescriptor: EditorDescriptor

    /** `performEditorAction` for the action the editor asked for. */
    fun performEditorAction()

    /** `requestHideSelf(0)` with the right flags. */
    fun hideInputView()

    /** Launches the settings activity. */
    fun openSettings()

    /** Applies a new keyboard height scale to the input view. */
    fun applyKeyboardHeightScale(scale: Float)

    /** Switches to the next input method (system picker when only one is enabled). */
    fun switchToNextInputMethod()
}

/**
 * Owns everything that mutates the editor through `InputConnection`.
 *
 * Invariants enforced here
 * ------------------------
 * 1. **Composing text is the single source of truth in the field.** In
 *    romanized mode the *roman* buffer is the source of truth and the Devanagari
 *    preview is always re-rendered from it, so deleting, switching scripts or
 *    re-rendering can never desynchronise the two.
 * 2. **Every delete is grapheme-cluster aligned.** Surrogate pairs (emoji) and
 *    Devanagari clusters (म + ा + त + ् + र) are never split, because
 *    `deleteSurroundingText` counts UTF-16 units.
 * 3. **Sensitive fields are literal-only.** No composition, no learning, no
 *    candidates; the caller guarantees the same for suggestions.
 * 4. **Reusable scratch buffers.** The roman buffer and the transliteration
 *    builder are reused across keystrokes; the only allocation on the hot path
 *    is the immutable String handed to the UI and the candidate worker.
 */
internal class CompositionController(private val host: ImeHost) {

    private val buffer = StringBuilder(INITIAL_BUFFER)
    private val previewBuilder = StringBuilder(INITIAL_BUFFER * 2)
    private val extractedRequest = ExtractedTextRequest().also {
        it.flags = 0
        it.hintMaxChars = EXTRACT_HINT_CHARS
        it.hintMaxLines = 1
    }

    private var composingActive = false

    // -----------------------------------------------------------------------
    // Left-of-caret text mirror
    // -----------------------------------------------------------------------
    //
    // `getTextBeforeCursor` is a *blocking* binder call into the app being typed in; on a busy editor (WebView,
    // chat apps, big documents) it routinely takes 5-50 ms and it used to run on every word start, every shift
    // refresh and every backspace. All writes go through this class, so it keeps a mirror of the text before the
    // caret (excluding our composing region) and serves every read from memory. The mirror is filled by one real
    // read, kept in sync by our own edits, and dropped whenever the editor might have changed behind our back
    // (focus change, caret moved by the user, composition dropped, Enter action, cursor glide).
    private val leftMirror = StringBuilder(MIRROR_MAX * 2)
    private var mirrorValid = false
    private var mirrorComplete = false
    private var lastSelfEditAt = 0L

    fun invalidateMirror() {
        mirrorValid = false
        mirrorComplete = false
        leftMirror.setLength(0)
    }

    /** Called for every `onUpdateSelection`: an update long after our last edit is the user/app moving the caret. */
    fun noteSelectionUpdate() {
        if (mirrorValid && SystemClock.uptimeMillis() - lastSelfEditAt > SELF_EDIT_WINDOW_MS) invalidateMirror()
    }

    private fun touched() {
        lastSelfEditAt = SystemClock.uptimeMillis()
    }

    private fun mirrorAppend(text: String) {
        if (!mirrorValid) return
        leftMirror.append(text)
        if (leftMirror.length > MIRROR_MAX * 2) {
            leftMirror.delete(0, leftMirror.length - MIRROR_MAX)
            mirrorComplete = false
        }
    }

    private fun mirrorDeleteLast(count: Int) {
        if (!mirrorValid) return
        val n = minOf(count, leftMirror.length)
        leftMirror.setLength(leftMirror.length - n)
        if (n < count) invalidateMirror()
    }

    private fun ensureMirror(ic: InputConnection): Boolean {
        if (mirrorValid) return true
        val raw = try {
            ic.getTextBeforeCursor(MIRROR_MAX, 0)?.toString()
        } catch (_: RuntimeException) {
            null
        } ?: return false
        val field = if (composingActive) fieldText else ""
        val stripped = if (field.isNotEmpty() && raw.endsWith(field)) raw.substring(0, raw.length - field.length) else raw
        leftMirror.setLength(0)
        leftMirror.append(stripped)
        mirrorValid = true
        mirrorComplete = raw.length < MIRROR_MAX
        return true
    }

    /** Text before the caret *outside* our composing region (the context the language model should see). */
    fun leftContextText(ic: InputConnection, max: Int): String {
        if (!ensureMirror(ic)) return ""
        val len = leftMirror.length
        return if (len <= max) leftMirror.toString() else leftMirror.substring(len - max)
    }

    /** True while the editor holds an active composing region of ours. */
    val hasComposition: Boolean get() = composingActive

    val romanLength: Int get() = buffer.length

    val hasRomanInput: Boolean get() = buffer.length > 0

    /** Immutable snapshot of the roman buffer for the UI and candidate worker. */
    fun romanText(): String = buffer.toString()

    fun isDigitOnlyBuffer(): Boolean {
        if (buffer.isEmpty()) return false
        for (index in buffer.indices) {
            if (buffer[index] !in '0'..'9') return false
        }
        return true
    }

    // -----------------------------------------------------------------------
    // Lifecycle
    // -----------------------------------------------------------------------

    /** Drops any composition (editor switch, input view hidden, mode switch). */
    fun reset(ic: InputConnection?) {
        if (composingActive) {
            try {
                ic?.finishComposingText()
            } catch (_: RuntimeException) {
                // The editor may already be gone; nothing to clean up.
            }
        }
        composingActive = false
        buffer.setLength(0)
        resetField()
        recentCommits.clear()
        invalidateMirror()
    }

    private fun resetField() {
        fieldText = ""
        bestRoman = ""
        bestText = ""
        sessionBest.clear()
    }

    /**
     * Recent `(committedWord, romanBuffer)` pairs so backspacing a trailing space restores the word's composition.
     */
    private val recentCommits = ArrayDeque<Pair<String, String>>(16)

    private fun recordCommit(word: String, roman: String) {
        if (word.isEmpty() || roman.isEmpty()) return
        if (recentCommits.size >= 16) recentCommits.removeFirst()
        recentCommits.addLast(word to roman)
    }

    fun popRecentCommitIfMatches(trailingWord: String): String? {
        val last = recentCommits.lastOrNull() ?: return null
        if (last.first != trailingWord) return null
        recentCommits.removeLast()
        return last.second
    }

    fun reopenComposition(ic: InputConnection, word: String, roman: String): Boolean {
        if (word.isEmpty() || roman.isEmpty()) return false
        return try {
            ic.beginBatchEdit()
            try {
                ic.deleteSurroundingText(word.length, 0)
                ic.setComposingText(word, 1)
            } finally {
                ic.endBatchEdit()
            }
            touched()
            mirrorDeleteLast(word.length)
            buffer.setLength(0)
            buffer.append(roman)
            fieldText = word
            bestRoman = roman
            bestText = word
            sessionBest[roman] = word
            composingActive = true
            true
        } catch (_: RuntimeException) {
            invalidateMirror()
            false
        }
    }

    /**
     * Model spellings already shown for prefixes of the word being typed. Backspacing (or retyping) back to a prefix
     * therefore shows the model's spelling on the very same frame instead of flashing the rule-based preview.
     */
    private val sessionBest = HashMap<String, String>()

    /**
     * Called from `onUpdateSelection`. When the framework reports that our
     * composing region vanished (the app rewrote the text, the user moved the
     * caret out of the composition), the roman buffer is stale and must be
     * dropped so the next keystroke starts a clean word instead of corrupting
     * what is already on screen.
     */
    fun reconcileSelection(composingStart: Int, composingEnd: Int, selectionStart: Int, selectionEnd: Int): Boolean {
        if (!composingActive) return false
        val compositionGone = composingStart < 0 || composingEnd < 0
        if (compositionGone) {
            composingActive = false
            buffer.setLength(0)
            resetField()
            invalidateMirror()
            return true
        }
        // Any selection outside the composing region means the caret was moved
        // (or the text was edited) underneath us.
        val outside = selectionStart < composingStart || selectionEnd > composingEnd
        if (outside) {
            composingActive = false
            buffer.setLength(0)
            resetField()
            recentCommits.clear()
            invalidateMirror()
            return true
        }
        return false
    }

    // -----------------------------------------------------------------------
    // Romanized (phonetic) input
    // -----------------------------------------------------------------------

    /** Appends a roman character and re-renders the preview. Returns the preview. */
    fun typeRoman(ic: InputConnection, text: String, devanagariDigits: Boolean): String? {
        if (text.isEmpty()) return null
        if (buffer.length + text.length > MAX_BUFFER) {
            // Extremely long uncommitted word: flush instead of growing forever.
            commitComposition(ic, buffer.toString())
        }
        buffer.append(text)
        return render(ic, devanagariDigits)
    }

    /** Removes one roman code point. Returns the new preview, or null when empty. */
    fun backspaceRoman(ic: InputConnection, devanagariDigits: Boolean): String? {
        if (buffer.isEmpty()) return null
        val deleteCount = if (buffer.length >= 2 &&
            Character.isLowSurrogate(buffer[buffer.length - 1]) &&
            Character.isHighSurrogate(buffer[buffer.length - 2])
        ) {
            2
        } else {
            1
        }
        buffer.setLength(buffer.length - deleteCount)
        if (buffer.isEmpty()) {
            try {
                ic.setComposingText("", 1)
                ic.finishComposingText()
                touched()
            } catch (_: RuntimeException) {
            }
            composingActive = false
            resetField()
            return ""
        }
        return render(ic, devanagariDigits)
    }

    /** Transliteration of the current buffer without touching the editor. */
    fun previewTransliteration(devanagariDigits: Boolean): String {
        if (buffer.isEmpty()) return ""
        previewBuilder.setLength(0)
        PhoneticEngine.transliterateInto(buffer, previewBuilder, devanagariDigits)
        return previewBuilder.toString()
    }

    /**
     * What the composing region currently shows. Devanagari at all times (like Gboard's Hindi transliteration):
     * the rule-based preview appears instantly on each keystroke and is upgraded in place to the TinyLM pick the
     * moment the model answers ([applyBest]). Nothing but this string is ever committed on Space.
     */
    private var fieldText: String = ""
    private var bestRoman: String = ""
    private var bestText: String = ""

    /** Exactly what the composing region currently shows. */
    fun composingFieldText(fallbackPreview: String): String =
        if (composingActive && fieldText.isNotEmpty()) fieldText else fallbackPreview

    /**
     * Upgrades the composing region to the model's pick for [roman]. No-op when the buffer has moved on, when the
     * text is already on screen, or when the composition is gone. Returns true when the editor was touched.
     */
    fun applyBest(ic: InputConnection, roman: String, text: String): Boolean {
        if (!composingActive || text.isEmpty() || buffer.length != roman.length) return false
        if (buffer.toString() != roman) return false
        bestRoman = roman
        bestText = text
        sessionBest[roman] = text
        if (text == fieldText) return false
        return try {
            ic.setComposingText(text, 1)
            touched()
            fieldText = text
            true
        } catch (_: RuntimeException) {
            false
        }
    }

    private fun render(ic: InputConnection, devanagariDigits: Boolean): String {
        previewBuilder.setLength(0)
        PhoneticEngine.transliterateInto(buffer, previewBuilder, devanagariDigits)
        val preview = previewBuilder.toString()
        val shown = if (bestText.isNotEmpty() && bestRoman.length == buffer.length && bestRoman.contentEquals(buffer)) {
            bestText
        } else {
            sessionBest[buffer.toString()] ?: preview
        }
        try {
            if (shown != fieldText || !composingActive) ic.setComposingText(shown, 1)
            touched()
            fieldText = shown
            composingActive = true
        } catch (_: RuntimeException) {
            composingActive = false
        }
        return preview
    }

    /**
     * Ends the composition, replacing it with [text] when provided.
     * Returns the text that was actually committed (may be empty).
     */
    fun commitComposition(ic: InputConnection, text: String?): String {
        val roman = buffer.toString()
        val payload = text ?: fieldText.ifEmpty { roman }
        buffer.setLength(0)
        composingActive = false
        resetField()
        if (payload.isNotEmpty()) {
            try {
                // commitText replaces the composing region in place; finishComposingText first would leave the
                // old composing text behind and the payload would be appended after it (duplicated words).
                ic.commitText(payload, 1)
                touched()
                mirrorAppend(payload)
                recordCommit(payload, roman)
            } catch (_: RuntimeException) {
                invalidateMirror()
                return payload
            }
        }
        return payload
    }

    // -----------------------------------------------------------------------
    // Literal input (English, Devanagari layouts, digits, emoji)
    // -----------------------------------------------------------------------

    fun commitText(ic: InputConnection, text: String, addSpaceAfter: Boolean = false, devanagariDigits: Boolean = false) {
        if (text.isEmpty()) return
        buffer.setLength(0)
        composingActive = false
        resetField()
        val payload = when {
            devanagariDigits && text.any { it in '0'..'9' } -> Devanagari.digitsToDevanagari(text)
            else -> text
        }
        try {
            if (addSpaceAfter) {
                ic.commitText(payload, 1)
                ic.commitText(" ", 1)
                touched()
                mirrorAppend(payload)
                mirrorAppend(" ")
            } else {
                ic.commitText(payload, 1)
                touched()
                mirrorAppend(payload)
            }
        } catch (_: RuntimeException) {
            // Editor went away between keystrokes.
            invalidateMirror()
        }
    }

    // -----------------------------------------------------------------------
    // Deletion (grapheme aware)
    // -----------------------------------------------------------------------

    /** Replaces [deleteChars] left of the caret and commits [replacement] in one batch edit. */
    fun replaceBeforeCaret(ic: InputConnection, deleteChars: Int, replacement: String, addSpaceAfter: Boolean = false) {
        if (replacement.isEmpty() && deleteChars <= 0) return
        buffer.setLength(0)
        composingActive = false
        resetField()
        try {
            ic.beginBatchEdit()
            try {
                if (deleteChars > 0) {
                    ic.deleteSurroundingText(deleteChars, 0)
                    mirrorDeleteLast(deleteChars)
                }
                if (replacement.isNotEmpty()) {
                    ic.commitText(replacement, 1)
                    mirrorAppend(replacement)
                }
                if (addSpaceAfter) {
                    ic.commitText(" ", 1)
                    mirrorAppend(" ")
                }
            } finally {
                ic.endBatchEdit()
            }
            touched()
        } catch (_: RuntimeException) {
            invalidateMirror()
        }
    }

    /** Deletes exactly one grapheme cluster. Returns true when something was deleted. */
    fun deleteCluster(ic: InputConnection): Boolean = deleteClusterAndReturn(ic) != null

    /** Deletes one grapheme cluster and returns the deleted text, or null if nothing was deleted. */
    fun deleteClusterAndReturn(ic: InputConnection): String? {
        val before = readTextBefore(ic, DELETE_LOOKBACK) ?: return null
        if (before.isEmpty()) return null
        val boundary = Graphemes.prevBoundary(before, before.length)
        val count = before.length - boundary
        if (count <= 0) return null
        val deleted = before.substring(boundary)
        return try {
            ic.deleteSurroundingText(count, 0)
            touched()
            mirrorDeleteLast(count)
            deleted
        } catch (_: RuntimeException) {
            invalidateMirror()
            null
        }
    }

    /** Deletes [count] UTF-16 units left of the caret (used by the double-space period). */
    fun deleteBefore(ic: InputConnection, count: Int) {
        try {
            ic.deleteSurroundingText(count, 0)
            touched()
            mirrorDeleteLast(count)
        } catch (_: RuntimeException) {
            invalidateMirror()
        }
    }

    /**
     * Deletes exactly one grapheme cluster to the right of the caret.
     *
     * The mirror of [deleteCluster]; used by the hardware Delete key. A cluster
     * is measured with the same rules as deletion to the left, so a surrogate
     * pair or a Devanagari conjunct is never cut in half.
     */
    fun deleteClusterForward(ic: InputConnection): Boolean {
        touched()
        val after = try {
            ic.getTextAfterCursor(DELETE_LOOKBACK, 0)?.toString()
        } catch (_: RuntimeException) {
            null
        } ?: return false
        if (after.isEmpty()) return false
        val boundary = Graphemes.nextBoundary(after, 0)
        val count = if (boundary <= 0) 1 else boundary
        return try {
            ic.deleteSurroundingText(0, count)
            true
        } catch (_: RuntimeException) {
            false
        }
    }

    /**
     * Deletes [count] whole words to the left of the caret, cluster aligned.
     * Returns how many words were actually consumed.
     */
    fun deleteWords(ic: InputConnection, count: Int): Int {
        if (count <= 0) return 0
        val before = readTextBefore(ic, DELETE_WORD_LOOKBACK) ?: return 0
        if (before.isEmpty()) return 0
        var cursor = before.length
        var consumed = 0
        while (consumed < count) {
            val next = Graphemes.prevWordBoundary(before, cursor)
            if (next == cursor) break
            cursor = next
            consumed++
        }
        if (consumed == 0) return 0
        val deleteCount = before.length - cursor
        return try {
            ic.deleteSurroundingText(deleteCount, 0)
            touched()
            mirrorDeleteLast(deleteCount)
            consumed
        } catch (_: RuntimeException) {
            invalidateMirror()
            0
        }
    }

    // -----------------------------------------------------------------------
    // Cursor movement (space-bar glide)
    // -----------------------------------------------------------------------

    /**
     * Moves the caret by [characters] positions using absolute offsets derived
     * from [InputConnection.getExtractedText].
     *
     * `getTextBeforeCursor` alone cannot express "move one character right", and
     * `setSelection` needs absolute document coordinates, so the extracted text
     * is the only correct tool here. The request object is reused to avoid
     * allocaring one per gesture step.
     */
    fun moveCursor(ic: InputConnection, characters: Int): Boolean {
        if (characters == 0) return false
        invalidateMirror()
        val extracted = try {
            ic.getExtractedText(extractedRequest, 0)
        } catch (_: RuntimeException) {
            null
        } ?: return false
        val text = extracted.text ?: return false
        val startOffset = extracted.startOffset
        val currentStart = extracted.selectionStart
        val currentEnd = extracted.selectionEnd
        if (currentStart < 0 || currentEnd < 0) return false
        if (currentStart != currentEnd) {
            // Collapse a selection to its edge in the direction of travel.
            val collapseTo = if (characters < 0) currentStart else currentEnd
            val target = (startOffset + collapseTo).coerceIn(startOffset, startOffset + text.length)
            return setSelectionSafely(ic, target)
        }
        val absolute = startOffset + currentStart
        val target = (absolute + characters).coerceIn(startOffset, startOffset + text.length)
        if (target == absolute) return false
        return setSelectionSafely(ic, target)
    }

    private fun setSelectionSafely(ic: InputConnection, position: Int): Boolean = try {
        ic.setSelection(position, position)
        true
    } catch (_: RuntimeException) {
        false
    }

    /** Selects the whole document (used by the clipboard panel's "select all"). */
    fun selectAll(ic: InputConnection): Boolean {
        invalidateMirror()
        val extracted = try {
            ic.getExtractedText(extractedRequest, 0)
        } catch (_: RuntimeException) {
            null
        } ?: return false
        val text = extracted.text ?: return false
        return setSelectionSafely(ic, extracted.startOffset) &&
            setSelectionSafely(ic, extracted.startOffset + text.length)
    }

    // -----------------------------------------------------------------------
    // Context helpers (capitalization, predictions)
    // -----------------------------------------------------------------------

    /** Replaces the text inside our composing region (roman buffer is untouched). */
    fun showComposing(ic: InputConnection, text: String): Boolean {
        if (!composingActive || text.isEmpty()) return false
        return try {
            ic.setComposingText(text, 1)
            true
        } catch (_: RuntimeException) {
            false
        }
    }

    /**
     * Padayog commit: removes the single space in front of the composing word and commits [text]
     * directly behind the previous word (राम + को -> रामको).
     */
    fun commitJoined(ic: InputConnection, text: String): String {
        val roman = buffer.toString()
        buffer.setLength(0)
        composingActive = false
        resetField()
        try {
            ic.beginBatchEdit()
            try {
                ic.setComposingText("", 1)
                val before = readTextBefore(ic, 2).orEmpty()
                if (before.endsWith(" ") && before.length == 2 && before[0] != ' ') {
                    ic.deleteSurroundingText(1, 0)
                    mirrorDeleteLast(1)
                }
                ic.commitText(text, 1)
            } finally {
                ic.endBatchEdit()
            }
            touched()
            mirrorAppend(text)
            recordCommit(text, roman)
        } catch (_: RuntimeException) {
            // editor went away
            invalidateMirror()
        }
        return text
    }

    /**
     * Last [count] characters before the caret (including our composing text, like the framework call), or null when
     * unavailable. Served from the in-memory mirror whenever it holds enough text; otherwise one real read.
     */
    fun readTextBefore(ic: InputConnection, count: Int): String? {
        if (ensureMirror(ic) && (leftMirror.length + fieldLengthIfComposing() >= count || mirrorComplete)) {
            val field = if (composingActive) fieldText else ""
            val total = leftMirror.length + field.length
            if (total <= count) return leftMirror.toString() + field
            val from = total - count
            return if (from >= leftMirror.length) field.substring(from - leftMirror.length)
            else leftMirror.substring(from) + field
        }
        return try {
            ic.getTextBeforeCursor(count, 0)?.toString()
        } catch (_: RuntimeException) {
            null
        }
    }

    private fun fieldLengthIfComposing(): Int = if (composingActive) fieldText.length else 0

    /**
     * True when the caret sits at a sentence start, which is what drives
     * auto-capitalization and the transient [ShiftState.AUTO].
     */
    fun isAtSentenceStart(ic: InputConnection): Boolean {
        val before = readTextBefore(ic, CAPITALIZATION_LOOKBACK) ?: return false
        if (before.isEmpty()) return true
        val trimmed = before.trimEnd()
        if (trimmed.isEmpty()) {
            // Only whitespace typed so far (e.g. after pressing space at the very
            // beginning): keep the sentence-start state across newlines only.
            for (index in before.indices.reversed()) {
                if (before[index] == '\n') return true
            }
            return true
        }
        val last = trimmed[trimmed.length - 1]
        return last == '.' || last == '!' || last == '?' || last == '\n' ||
            last == Devanagari.DANDA || last == Devanagari.DOUBLE_DANDA ||
            last == '\u2026'
    }

    /** The word immediately left of the caret, used for bigram prediction. */
    /**
     * Trailing words of the line the caret is on, nearest first.
     *
     * Used to seed next-word prediction with real context. One read, then pure
     * in-memory work, so it costs a single `getTextBeforeCursor` on the main
     * thread and never touches the editor again.
     */
    fun wordsOnCurrentLine(ic: InputConnection, limit: Int): List<String> {
        if (limit <= 0) return emptyList()
        val before = readTextBefore(ic, CONTEXT_LINE_LOOKBACK) ?: return emptyList()
        if (before.isEmpty()) return emptyList()
        var end = before.length
        while (end > 0) {
            val previous = before[end - 1]
            if (previous == '\n' || previous == '\r' || previous == Devanagari.DANDA) break
            end--
        }
        if (end >= before.length) return emptyList()
        val words = ArrayList<String>(limit)
        var cursor = before.length
        while (cursor > end && words.size < limit) {
            while (cursor > end && before[cursor - 1].isWhitespace()) cursor--
            if (cursor <= end) break
            val start = Graphemes.prevWordBoundary(before, cursor)
            if (start >= cursor) break
            words.add(before.substring(start, cursor))
            cursor = start
        }
        return words
    }

    fun previousWord(ic: InputConnection): String? {
        val before = readTextBefore(ic, PREVIOUS_WORD_LOOKBACK) ?: return null
        return trailingWord(before)
    }

    /**
     * The last word of [text], or null when there is none.
     *
     * Pure: no editor access, so callers that already hold a string (for example
     * after stripping their own composing region off the tail) can reuse the
     * exact same word-boundary rules.
     */
    fun trailingWord(text: String): String? {
        if (text.isEmpty()) return null
        var end = text.length
        // Skip trailing whitespace and punctuation.
        while (end > 0 && !Devanagari.isWordChar(text[end - 1])) end--
        if (end == 0) return null
        val start = Graphemes.prevWordBoundary(text, end)
        if (start >= end) return null
        return text.substring(start, end)
    }

    /** Clears the roman buffer without touching the editor's composed text. */
    fun clearBuffer() {
        buffer.setLength(0)
        composingActive = false
        resetField()
    }

    private companion object {
        const val MIRROR_MAX = 320
        const val SELF_EDIT_WINDOW_MS = 400L
        const val INITIAL_BUFFER = 64
        const val MAX_BUFFER = 128
        const val DELETE_LOOKBACK = 32
        const val DELETE_WORD_LOOKBACK = 160
        const val CAPITALIZATION_LOOKBACK = 16
        const val CONTEXT_LINE_LOOKBACK = 240
        const val PREVIOUS_WORD_LOOKBACK = 64
        const val EXTRACT_HINT_CHARS = 512
    }
}
