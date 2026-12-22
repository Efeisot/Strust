import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';

/// Lightweight pure-Flutter renderer for fenced code blocks, bold, and inline code.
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
    final scheme = Theme.of(context).colorScheme;
    final style = baseStyle ??
        Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: scheme.onSurface,
              height: 1.48,
            ) ??
        TextStyle(color: scheme.onSurface, height: 1.48);

    final segments = _splitCodeFences(text);
    if (segments.length == 1 && !segments.first.isCode) {
      return _buildProse(segments.first.body, style, scheme);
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
            _buildProse(segments[i].body.trim(), style, scheme),
        ],
      ],
    );
  }

  Widget _buildProse(String raw, TextStyle style, ColorScheme scheme) {
    final spans = _parseInline(raw, style, scheme);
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

  static List<InlineSpan> _parseInline(
    String input,
    TextStyle base,
    ColorScheme scheme,
  ) {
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
            backgroundColor: scheme.surfaceContainerHighest,
            color: scheme.primary,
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
    final scheme = Theme.of(context).colorScheme;
    return ClipRRect(
      borderRadius: BorderRadius.circular(20),
      child: Container(
        color: scheme.surfaceContainerLowest,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
              color: scheme.surfaceContainerHigh,
              child: Row(
                children: [
                  Text(
                    language.isEmpty ? 'code' : language,
                    style: TextStyle(
                      fontSize: 11.5,
                      fontFamily: 'monospace',
                      fontWeight: FontWeight.w600,
                      color: scheme.onSurfaceVariant,
                    ),
                  ),
                  const Spacer(),
                  InkWell(
                    borderRadius: BorderRadius.circular(10),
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
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 6,
                        vertical: 2,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            Icons.copy,
                            size: 13,
                            color: scheme.onSurfaceVariant,
                          ),
                          const SizedBox(width: 4),
                          Text(
                            context.l10n.copyLabel,
                            style: TextStyle(
                              fontSize: 11.5,
                              color: scheme.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              padding: const EdgeInsets.all(14),
              child: SelectableText(
                code,
                style: TextStyle(
                  fontFamily: 'monospace',
                  fontSize: 12.5,
                  height: 1.45,
                  color: scheme.onSurface,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
