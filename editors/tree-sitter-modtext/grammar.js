/**
 * @file A tree-sitter grammar for %Text (ModText), for highlighting.
 * @license MIT OR Apache-2.0
 *
 * It follows the "Syntax reference" in the project's REFERENCE.mt, as far as a grammar which reads
 * a line at a time can: a style or a literal which runs over a line ending is not seen as one.
 * What depends on more than the grammar can say (where a line begins, how long a fence is,
 * whether a style symbol opens or closes) is decided by src/scanner.c.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const RAW_PROCESSORS = ['%Literal', '%LiteralBlock', '%escape', '%Html', '%HtmlBlock'];

module.exports = grammar({
  name: 'modtext',

  // Space and line endings mean something, so nothing is skipped.
  extras: _ => [],

  externals: $ => [
    $.heading_marker,
    $.comment,
    $.list_marker,
    $.fence_open,
    $.fence_close,
    $.code_line,
    $._bold_open,
    $._bold_close,
    $._italic_open,
    $._italic_close,
    $._underline_open,
    $._underline_close,
    $._strike_open,
    $._strike_close,
    $._word,
    $._space,
    $.raw_text,
    $._error_sentinel,
  ],

  rules: {
    document: $ => repeat(choice($._line_start, $._inline, $._newline)),

    _newline: _ => /\r?\n/,

    // What can only begin a line.
    _line_start: $ => choice($.heading, $.comment, $.list_marker, $.literal_block),

    heading: $ => prec.right(seq($.heading_marker, repeat($._inline))),

    literal_block: $ => prec.right(seq(
      $.fence_open,
      optional($.info),
      $._newline,
      optional($.code),
      optional($.fence_close),
    )),
    info: _ => token.immediate(/[^\n`]+/),
    code: $ => prec.right(repeat1(choice($.code_line, $._newline))),

    _inline: $ => choice(
      $.escape,
      $.literal,
      $.bold,
      $.italic,
      $.underline,
      $.strike,
      $.block,
      $.comment_block,
      $.raw_block,
      $.braces,
      $._word,
      $._space,
      $._punctuation,
      $._percent,
    ),

    escape: _ => /\\[^\n]/,

    // Text between backticks, which may begin by naming a processor.
    literal: $ => seq(
      '`',
      optional($.literal_name),
      alias(token.immediate(/[^`\n]+/), $.literal_text),
      token.immediate('`'),
    ),
    literal_name: _ => token.immediate(prec(1, /\[[A-Za-z][A-Za-z0-9_-]*\] /)),

    bold: $ => seq(alias($._bold_open, $.style_delimiter), repeat1($._inline), alias($._bold_close, $.style_delimiter)),
    italic: $ => seq(alias($._italic_open, $.style_delimiter), repeat1($._inline), alias($._italic_close, $.style_delimiter)),
    underline: $ => seq(alias($._underline_open, $.style_delimiter), repeat1($._inline), alias($._underline_close, $.style_delimiter)),
    strike: $ => seq(alias($._strike_open, $.style_delimiter), repeat1($._inline), alias($._strike_close, $.style_delimiter)),

    // %Name[parameters]{body}: a name is a block's only when one of the two follows it.
    block: $ => prec(1, seq(
      alias($._percent_name, $.processor),
      choice(seq($.params, optional($.body)), $.body),
    )),
    _percent_name: _ => /%[A-Za-z][A-Za-z0-9_-]*/,

    params: $ => seq(
      token.immediate(prec(2, '[')),
      repeat(choice($.named, $._value, ',', /[ \t\r\n]+/)),
      ']',
    ),
    named: $ => seq(alias($.symbol, $.param_name), '=', $._value),
    _value: $ => choice($.string, $.number, $.symbol),
    string: $ => seq('"', repeat(choice($.escape, /[^"\\]+/)), '"'),
    number: _ => /[-+]?\d+(\.\d+)?([eE][-+]?\d+)?/,
    symbol: _ => /[A-Za-z][A-Za-z0-9_-]*/,

    body: $ => seq(
      token.immediate(prec(2, '{')),
      repeat(choice($._line_start, $._inline, $._newline)),
      '}',
    ),

    // A comment as a block, and the processors whose bodies are taken as written.
    comment_block: $ => prec(1, seq(alias('%Comment', $.processor), optional($.params), $._raw_body)),
    raw_block: $ => prec(1, seq(alias(choice(...RAW_PROCESSORS), $.processor), optional($.params), $._raw_body)),
    _raw_body: $ => seq(token.immediate(prec(2, '{')), optional($.raw_text), '}'),

    // Braces which are only text must balance.
    braces: $ => seq('{', repeat(choice($._inline, $._newline)), '}'),

    // Text which could have been markup and was not.
    _punctuation: _ => /[^\s\p{L}\p{N}\\%{}`]|`/,
    _percent: $ => choice('%', $._percent_name, '%Comment', ...RAW_PROCESSORS),
  },
});
