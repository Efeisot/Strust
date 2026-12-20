import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../theme/strust_theme.dart';

/// Lightweight pure-Flutter renderer for fenced code blocks, bold, inline code, and lists.
class MarkdownText extends StatelessWidget {
  final String text;
  final TextStyle? baseStyle;

  const MarkdownText({
    super.key,
    required this.text,
    this.baseStyle,
  });

  @override
  Widget build(BuildContext context) {
    final style = baseStyle ??
        Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: StrustTheme.textPrimary,
              height: 1.45,
            ) ??
        const TextStyle(color: StrustTheme.textPrimary, height: 1.45);

    final segments = _splitCodeFences(text);
    if (segments.length == 1 && !segments.first.isCode) {
      return _buildProse(segments.first.body, style);
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (var i = 0; i < segments.length; i++) ...[
          if (i > 0) const SizedBox(height: 8),
          if (segments[i].isCode)
            _CodeBlock(
              language: segments[i].language,
              code: segments[i].body,
            )
          else if (segments[i].body.trim().isNotEmpty)
            _buildProse(segments[i].body.trim(), style),
        ],
      ],
    );
  }

  Widget _buildProse(String raw, TextStyle style) {
    final spans = _parseInline(raw, style);
    return SelectableText.rich(TextSpan(children: spans));
  }

  static List<_Segment> _splitCodeFences(String input) {
    final regex = RegExp(r'```([a-zA-Z0-9_+-]*)\n?([\s\S]*?)```');
    final result = <_Segment>[];
    var cursor = 0;
    for (final match in regex.allMatches(input)) {
      if (match.start > cursor) {
        result.add(_Segment(
          isCode: false,
          body: input.substring(cursor, match.start),
        ));
      }
      result.add(_Segment(
        isCode: true,
        language: (match.group(1) ?? '').trim(),
        body: (match.group(2) ?? '').replaceFirst(RegExp(r'\n$'), ''),
      ));
      cursor = match.end;
    }
    if (cursor < input.length) {
      result.add(_Segment(
        isCode: false,
        body: input.substring(cursor),
      ));
    }
    if (result.isEmpty) {
      result.add(_Segment(isCode: false, body: input));
    }
    return result;
  }

  static List<InlineSpan> _parseInline(String input, TextStyle base) {
    final pattern = RegExp(r'(`[^`\n]+`|\*\*[^*\n]+\*\*)');
    final spans = <InlineSpan>[];
    var cursor = 0;
    for (final match in pattern.allMatches(input)) {
      if (match.start > cursor) {
        spans.add(TextSpan(
          text: input.substring(cursor, match.start),
          style: base,
        ));
      }
      final token = match.group(0)!;
      if (token.startsWith('`') && token.endsWith('`')) {
        spans.add(TextSpan(
          text: ' ${token.substring(1, token.length - 1)} ',
          style: base.copyWith(
            fontFamily: 'monospace',
            fontSize: (base.fontSize ?? 14) - 1,
            backgroundColor: StrustTheme.surfaceElevated,
            color: const Color(0xFF93C5FD),
          ),
        ));
      } else if (token.startsWith('**') && token.endsWith('**')) {
        spans.add(TextSpan(
          text: token.substring(2, token.length - 2),
          style: base.copyWith(fontWeight: FontWeight.w700),
        ));
      }
      cursor = match.end;
    }
    if (cursor < input.length) {
      spans.add(TextSpan(text: input.substring(cursor), style: base));
    }
    return spans;
  }
}

class _Segment {
  final bool isCode;
  final String language;
  final String body;

  const _Segment({
    required this.isCode,
    this.language = '',
    required this.body,
  });
}

class _CodeBlock extends StatelessWidget {
  final String language;
  final String code;

  const _CodeBlock({required this.language, required this.code});

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: const Color(0xFF0A0C10),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: StrustTheme.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: const BoxDecoration(
              color: StrustTheme.surfaceElevated,
              borderRadius: BorderRadius.vertical(top: Radius.circular(9)),
              border: Border(bottom: BorderSide(color: StrustTheme.border)),
            ),
            child: Row(
              children: [
                Text(
                  language.isEmpty ? 'code' : language,
                  style: const TextStyle(
                    fontSize: 11,
                    fontFamily: 'monospace',
                    color: StrustTheme.textSecondary,
                  ),
                ),
                const Spacer(),
                InkWell(
                  onTap: () {
                    final l10n = context.l10n;
                    Clipboard.setData(ClipboardData(text: code));
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(
                        content: Text(l10n.codeCopied),
                        duration: const Duration(seconds: 1),
                      ),
                    );
                  },
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      const Icon(Icons.copy, size: 13, color: StrustTheme.textSecondary),
                      const SizedBox(width: 4),
                      Text(
                        context.l10n.copyLabel,
                        style: const TextStyle(fontSize: 11, color: StrustTheme.textSecondary),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.all(12),
            child: SelectableText(
              code,
              style: const TextStyle(
                fontFamily: 'monospace',
                fontSize: 12.5,
                height: 1.45,
                color: Color(0xFFE2E8F0),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
