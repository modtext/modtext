// What the grammar cannot say for itself: where a line begins, how long a fence is, and whether
// a style symbol opens or closes a style.
//
// The rules are those of the "Syntax reference" in the project's REFERENCE.mt.  A style symbol
// opens after the start of the text, whitespace or punctuation and before something other than
// whitespace; it closes after something other than whitespace and before the end of the text,
// whitespace or punctuation.  To know what came before a symbol, this scanner reads words and
// runs of space itself and remembers which it read last; anything else between is punctuation.

#include "tree_sitter/alloc.h"
#include "tree_sitter/parser.h"

#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <wctype.h>

enum TokenType {
  HEADING_MARKER,
  COMMENT,
  LIST_MARKER,
  FENCE_OPEN,
  FENCE_CLOSE,
  CODE_LINE,
  BOLD_OPEN,
  BOLD_CLOSE,
  ITALIC_OPEN,
  ITALIC_CLOSE,
  UNDERLINE_OPEN,
  UNDERLINE_CLOSE,
  STRIKE_OPEN,
  STRIKE_CLOSE,
  WORD,
  SPACE,
  RAW_TEXT,
  ERROR_SENTINEL,
};

enum Before { BEFORE_SPACE, BEFORE_WORD, BEFORE_OTHER };

#define NOWHERE UINT32_MAX

typedef struct {
  // How many backticks opened the literal block being read.
  uint16_t fence;
  // What the last word or run of space this scanner read was, and the column it ended at.  If
  // the next symbol is not at that column, something else came between.
  uint8_t before;
  uint32_t end_column;
} Scanner;

static void advance(TSLexer *lexer) { lexer->advance(lexer, false); }

static bool at_line_end(TSLexer *lexer) {
  return lexer->eof(lexer) || lexer->lookahead == '\n' || lexer->lookahead == '\r';
}

static bool is_blank(int32_t c) { return c == ' ' || c == '\t'; }

// Letters and digits.  Anything beyond ASCII is taken to be a letter.
static bool is_word(int32_t c) { return c >= 0x80 || iswalnum((wint_t)c); }

static int style_of(int32_t c) {
  switch (c) {
    case '*': return 0;
    case '/': return 1;
    case '_': return 2;
    case '~': return 3;
    default: return -1;
  }
}

// Whether the rest of the line holds something which could close a style opened by `symbol`.
// Without one the symbol is only text, and opening a style would be an error to the end of
// the line.
static bool closes_later(TSLexer *lexer, int32_t symbol) {
  int32_t previous = 0;
  bool any = false;
  while (!at_line_end(lexer)) {
    int32_t c = lexer->lookahead;
    if (c == '\\') {
      advance(lexer);
      if (!at_line_end(lexer)) {
        previous = lexer->lookahead;
        any = true;
        advance(lexer);
      }
      continue;
    }
    advance(lexer);
    if (c == symbol && any && !is_blank(previous) && (at_line_end(lexer) || !is_word(lexer->lookahead))) {
      return true;
    }
    previous = c;
    any = true;
  }
  return false;
}

static bool found(TSLexer *lexer, Scanner *scanner, enum TokenType token, uint8_t before, uint32_t end_column) {
  lexer->result_symbol = token;
  scanner->before = before;
  scanner->end_column = end_column;
  return true;
}

// A style symbol, with the lexer on it: decide whether it closes a style, opens one, or is text.
static bool scan_style(TSLexer *lexer, Scanner *scanner, const bool *valid, uint8_t before) {
  int32_t symbol = lexer->lookahead;
  int style = style_of(symbol);
  enum TokenType open = (enum TokenType)(BOLD_OPEN + 2 * style);
  enum TokenType close = (enum TokenType)(BOLD_CLOSE + 2 * style);
  advance(lexer);
  lexer->mark_end(lexer);
  uint32_t end_column = lexer->get_column(lexer);
  bool ends = at_line_end(lexer);
  int32_t next = lexer->lookahead;
  if (valid[close] && before != BEFORE_SPACE && (ends || !is_word(next))) {
    return found(lexer, scanner, close, BEFORE_OTHER, end_column);
  }
  if (valid[open] && before != BEFORE_WORD && !ends && !is_blank(next) && closes_later(lexer, symbol)) {
    return found(lexer, scanner, open, BEFORE_OTHER, end_column);
  }
  return false;
}

// The body of a processor which takes text as written: up to the brace which closes it.
static bool scan_raw(TSLexer *lexer, Scanner *scanner) {
  unsigned depth = 0;
  bool any = false;
  while (!lexer->eof(lexer)) {
    int32_t c = lexer->lookahead;
    if (c == '\\') {
      advance(lexer);
      any = true;
      if (lexer->lookahead == '{' || lexer->lookahead == '}' || lexer->lookahead == '\\') {
        advance(lexer);
      }
      continue;
    }
    if (c == '{') {
      depth++;
    } else if (c == '}') {
      if (depth == 0) {
        break;
      }
      depth--;
    }
    advance(lexer);
    any = true;
  }
  return any && found(lexer, scanner, RAW_TEXT, BEFORE_OTHER, NOWHERE);
}

// A line within a literal block: the fence which closes it, or a line of its text.
static bool scan_code(TSLexer *lexer, Scanner *scanner, const bool *valid) {
  if (at_line_end(lexer)) {
    return false;
  }
  while (is_blank(lexer->lookahead)) {
    advance(lexer);
  }
  uint16_t ticks = 0;
  while (lexer->lookahead == '`') {
    advance(lexer);
    ticks++;
  }
  if (ticks > 0 && ticks >= scanner->fence && valid[FENCE_CLOSE]) {
    lexer->mark_end(lexer);
    while (is_blank(lexer->lookahead)) {
      advance(lexer);
    }
    if (at_line_end(lexer)) {
      scanner->fence = 0;
      return found(lexer, scanner, FENCE_CLOSE, BEFORE_OTHER, NOWHERE);
    }
  }
  if (!valid[CODE_LINE]) {
    return false;
  }
  while (!at_line_end(lexer)) {
    advance(lexer);
  }
  lexer->mark_end(lexer);
  return found(lexer, scanner, CODE_LINE, BEFORE_OTHER, NOWHERE);
}

// The start of a line: a heading, a comment, a list marker, a literal block, or none of them.
static bool scan_line_start(TSLexer *lexer, Scanner *scanner, const bool *valid) {
  bool indented = false;
  while (is_blank(lexer->lookahead)) {
    advance(lexer);
    indented = true;
  }
  // Failing all else, the indentation is a run of space.
  lexer->mark_end(lexer);
  uint32_t indent_column = lexer->get_column(lexer);
  bool space = indented && valid[SPACE] && found(lexer, scanner, SPACE, BEFORE_SPACE, indent_column);
  int32_t c = lexer->lookahead;
  if (at_line_end(lexer)) {
    return space;
  }

  if (c == ';') {
    if (!valid[COMMENT]) {
      return space;
    }
    while (!at_line_end(lexer)) {
      advance(lexer);
    }
    lexer->mark_end(lexer);
    return found(lexer, scanner, COMMENT, BEFORE_OTHER, NOWHERE);
  }

  if (c == '`') {
    uint16_t ticks = 0;
    while (lexer->lookahead == '`') {
      advance(lexer);
      ticks++;
    }
    if (ticks < 3 || !valid[FENCE_OPEN]) {
      return space;
    }
    lexer->mark_end(lexer);
    // What follows the fence cannot hold a backtick.
    while (!at_line_end(lexer)) {
      if (lexer->lookahead == '`') {
        // The mark has moved, so there is no falling back to the indentation.
        return false;
      }
      advance(lexer);
    }
    scanner->fence = ticks;
    return found(lexer, scanner, FENCE_OPEN, BEFORE_OTHER, NOWHERE);
  }

  if (c == '#') {
    unsigned count = 0;
    while (lexer->lookahead == '#') {
      advance(lexer);
      count++;
    }
    if (count <= 6 && lexer->lookahead == ' ' && valid[HEADING_MARKER]) {
      lexer->mark_end(lexer);
      return found(lexer, scanner, HEADING_MARKER, BEFORE_OTHER, NOWHERE);
    }
    if (count <= 3 && lexer->lookahead == ')' && valid[LIST_MARKER]) {
      advance(lexer);
      if (at_line_end(lexer) || is_blank(lexer->lookahead)) {
        lexer->mark_end(lexer);
        return found(lexer, scanner, LIST_MARKER, BEFORE_OTHER, NOWHERE);
      }
    }
    return space;
  }

  if (is_word(c)) {
    // A marker is a number or a single letter; anything else is a word.
    unsigned length = 0;
    bool digits = true;
    while (is_word(lexer->lookahead)) {
      digits = digits && iswdigit((wint_t)lexer->lookahead);
      advance(lexer);
      length++;
    }
    uint32_t word_column = lexer->get_column(lexer);
    if (!indented) {
      lexer->mark_end(lexer);
    }
    if ((digits || length == 1) && lexer->lookahead == ')' && valid[LIST_MARKER]) {
      advance(lexer);
      if (at_line_end(lexer) || is_blank(lexer->lookahead)) {
        lexer->mark_end(lexer);
        return found(lexer, scanner, LIST_MARKER, BEFORE_OTHER, NOWHERE);
      }
    }
    if (indented) {
      return space;
    }
    return valid[WORD] && found(lexer, scanner, WORD, BEFORE_WORD, word_column);
  }

  // Up to three symbols, each of which may be escaped, then a closing parenthesis.
  int32_t first = c;
  uint32_t first_column = 0;
  int32_t after_first = 0;
  bool first_ends = false;
  unsigned count = 0;
  while (count < 3 && !at_line_end(lexer) && !is_blank(lexer->lookahead) && lexer->lookahead != ')' &&
         !is_word(lexer->lookahead)) {
    if (lexer->lookahead == '\\') {
      advance(lexer);
      if (at_line_end(lexer)) {
        break;
      }
    }
    advance(lexer);
    count++;
    if (count == 1) {
      // Not indented, the first symbol may yet be a style opening: note where it ends.
      if (!indented) {
        lexer->mark_end(lexer);
      }
      first_column = lexer->get_column(lexer);
      first_ends = at_line_end(lexer);
      after_first = lexer->lookahead;
    }
  }
  if (count >= 1 && lexer->lookahead == ')' && valid[LIST_MARKER]) {
    advance(lexer);
    if (at_line_end(lexer) || is_blank(lexer->lookahead)) {
      lexer->mark_end(lexer);
      return found(lexer, scanner, LIST_MARKER, BEFORE_OTHER, NOWHERE);
    }
  }
  if (indented) {
    return space;
  }
  int style = style_of(first);
  if (count >= 1 && style >= 0) {
    enum TokenType open = (enum TokenType)(BOLD_OPEN + 2 * style);
    if (valid[open] && !first_ends && !is_blank(after_first)) {
      // The symbols passed over on the way here are not looked at again; that the style is
      // closed somewhere later on the line is what matters.
      if (after_first == first && count >= 2) {
        // The same symbol twice, as in **: a style within a style.
        return found(lexer, scanner, open, BEFORE_OTHER, first_column);
      }
      if (closes_later(lexer, first)) {
        return found(lexer, scanner, open, BEFORE_OTHER, first_column);
      }
    }
  }
  return false;
}

void *tree_sitter_modtext_external_scanner_create(void) {
  Scanner *scanner = (Scanner *)ts_calloc(1, sizeof(Scanner));
  scanner->end_column = NOWHERE;
  return scanner;
}

void tree_sitter_modtext_external_scanner_destroy(void *payload) { ts_free(payload); }

unsigned tree_sitter_modtext_external_scanner_serialize(void *payload, char *buffer) {
  memcpy(buffer, payload, sizeof(Scanner));
  return sizeof(Scanner);
}

void tree_sitter_modtext_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  Scanner *scanner = (Scanner *)payload;
  if (length == sizeof(Scanner)) {
    memcpy(scanner, buffer, sizeof(Scanner));
  } else {
    memset(scanner, 0, sizeof(Scanner));
    scanner->end_column = NOWHERE;
  }
}

bool tree_sitter_modtext_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid) {
  Scanner *scanner = (Scanner *)payload;
  // Everything is valid while the parser recovers from an error, and nothing here helps then.
  if (valid[ERROR_SENTINEL]) {
    return false;
  }
  if (valid[RAW_TEXT]) {
    return scan_raw(lexer, scanner);
  }
  if (valid[CODE_LINE] || (valid[FENCE_CLOSE] && scanner->fence > 0 && lexer->get_column(lexer) == 0)) {
    if (valid[CODE_LINE] || !valid[WORD]) {
      return scan_code(lexer, scanner, valid);
    }
  }

  uint32_t column = lexer->get_column(lexer);
  if (column == 0) {
    scanner->end_column = NOWHERE;
    bool line_start = valid[HEADING_MARKER] || valid[COMMENT] || valid[LIST_MARKER] || valid[FENCE_OPEN];
    if (line_start) {
      return scan_line_start(lexer, scanner, valid);
    }
  }
  uint8_t before = column == 0 ? BEFORE_SPACE : (scanner->end_column == column ? scanner->before : BEFORE_OTHER);

  int32_t c = lexer->lookahead;
  if (lexer->eof(lexer)) {
    return false;
  }
  if (is_blank(c)) {
    if (!valid[SPACE]) {
      return false;
    }
    while (is_blank(lexer->lookahead)) {
      advance(lexer);
    }
    return found(lexer, scanner, SPACE, BEFORE_SPACE, lexer->get_column(lexer));
  }
  if (is_word(c)) {
    if (!valid[WORD]) {
      return false;
    }
    while (is_word(lexer->lookahead)) {
      advance(lexer);
    }
    return found(lexer, scanner, WORD, BEFORE_WORD, lexer->get_column(lexer));
  }
  if (style_of(c) >= 0) {
    return scan_style(lexer, scanner, valid, before);
  }
  return false;
}
