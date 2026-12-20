import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../theme/strust_theme.dart';
import '../widgets/markdown_text.dart';
import '../widgets/sampling_sheet.dart';

class ChatScreen extends StatefulWidget {
  final Conversation conversation;
  final List<Conversation> conversations;
  final List<String> models;
  final String? activeModel;
  final int contextLimit;
  final SamplingSettings sampling;
  final bool isStreaming;
  final bool isConnected;
  final ValueChanged<String> onSend;
  final VoidCallback onStop;
  final VoidCallback onRegenerate;
  final ValueChanged<int> onDeleteMessage;
  final VoidCallback onNewConversation;
  final ValueChanged<String> onSelectConversation;
  final ValueChanged<String> onDeleteConversation;
  final ValueChanged<String> onSelectModel;
  final ValueChanged<SamplingSettings> onSamplingChanged;
  final VoidCallback onOpenConnect;

  const ChatScreen({
    super.key,
    required this.conversation,
    required this.conversations,
    required this.models,
    required this.activeModel,
    this.contextLimit = 4096,
    required this.sampling,
    required this.isStreaming,
    required this.isConnected,
    required this.onSend,
    required this.onStop,
    required this.onRegenerate,
    required this.onDeleteMessage,
    required this.onNewConversation,
    required this.onSelectConversation,
    required this.onDeleteConversation,
    required this.onSelectModel,
    required this.onSamplingChanged,
    required this.onOpenConnect,
  });

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final _promptCtrl = TextEditingController();
  final _scrollCtrl = ScrollController();

  @override
  void dispose() {
    _promptCtrl.dispose();
    _scrollCtrl.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(covariant ChatScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.isStreaming && _scrollCtrl.hasClients) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (_scrollCtrl.hasClients) {
          _scrollCtrl.animateTo(
            _scrollCtrl.position.maxScrollExtent,
            duration: const Duration(milliseconds: 120),
            curve: Curves.easeOut,
          );
        }
      });
    }
  }

  void _submit([String? preset]) {
    final text = (preset ?? _promptCtrl.text).trim();
    if (text.isEmpty || widget.isStreaming) return;
    if (preset == null) _promptCtrl.clear();
    widget.onSend(text);
  }

  void _exportMarkdown() {
    final l10n = context.l10n;
    final md = widget.conversation.toMarkdown();
    Clipboard.setData(ClipboardData(text: md));
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(l10n.markdownCopied)),
    );
  }

  void _openConversationsSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (ctx) {
        final l10n = context.l10n;
        return SafeArea(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight: MediaQuery.of(ctx).size.height * 0.65,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 16, 12, 8),
                  child: Row(
                    children: [
                      Text(
                        l10n.conversations,
                        style: Theme.of(ctx).textTheme.titleMedium?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                      ),
                      const Spacer(),
                      if (widget.conversation.messages.isNotEmpty)
                        IconButton(
                          tooltip: l10n.exportMarkdown,
                          icon: const Icon(Icons.description_outlined, size: 19),
                          onPressed: () {
                            Navigator.of(ctx).pop();
                            _exportMarkdown();
                          },
                        ),
                      FilledButton.tonalIcon(
                        onPressed: () {
                          Navigator.of(ctx).pop();
                          widget.onNewConversation();
                        },
                        icon: const Icon(Icons.add, size: 18),
                        label: Text(l10n.newLabel),
                      ),
                    ],
                  ),
                ),
                const Divider(height: 1),
                Flexible(
                  child: ListView.builder(
                    shrinkWrap: true,
                    itemCount: widget.conversations.length,
                    itemBuilder: (_, i) {
                      final conv = widget.conversations[i];
                      final active = conv.id == widget.conversation.id;
                      return ListTile(
                        selected: active,
                        selectedTileColor: StrustTheme.accentSoft,
                        leading: Icon(
                          active
                              ? Icons.chat_bubble
                              : Icons.chat_bubble_outline,
                          size: 18,
                          color: active
                              ? StrustTheme.accent
                              : StrustTheme.textSecondary,
                        ),
                        title: Text(
                          conv.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        subtitle: Text(
                          l10n.convSubtitle(
                            conv.messages.length,
                            conv.estimatedTokens,
                          ),
                          style: const TextStyle(
                            fontSize: 11,
                            color: StrustTheme.textMuted,
                          ),
                        ),
                        trailing: widget.conversations.length > 1
                            ? IconButton(
                                icon: const Icon(Icons.delete_outline, size: 18),
                                onPressed: () {
                                  Navigator.of(ctx).pop();
                                  widget.onDeleteConversation(conv.id);
                                },
                              )
                            : null,
                        onTap: () {
                          Navigator.of(ctx).pop();
                          widget.onSelectConversation(conv.id);
                        },
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  void _openSamplingSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => SamplingSheet(
        initial: widget.sampling,
        onSave: widget.onSamplingChanged,
      ),
    );
  }

  void _openModelPicker() {
    if (widget.models.isEmpty) {
      widget.onOpenConnect();
      return;
    }
    showModalBottomSheet<void>(
      context: context,
      builder: (ctx) {
        final l10n = context.l10n;
        return SafeArea(
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.symmetric(vertical: 8),
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
                child: Text(
                  l10n.selectModel,
                  style: const TextStyle(
                    fontWeight: FontWeight.w600,
                    fontSize: 16,
                  ),
                ),
              ),
              const Divider(height: 1),
              for (final m in widget.models)
                ListTile(
                  leading: Icon(
                    m == widget.activeModel
                        ? Icons.radio_button_checked
                        : Icons.radio_button_off,
                    color: m == widget.activeModel
                        ? StrustTheme.accent
                        : StrustTheme.textSecondary,
                  ),
                  title: Text(m, overflow: TextOverflow.ellipsis),
                  onTap: () {
                    Navigator.of(ctx).pop();
                    widget.onSelectModel(m);
                  },
                ),
            ],
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final messages = widget.conversation.messages;
    final approxTokens = widget.conversation.estimatedTokens;
    final limit = widget.contextLimit > 0 ? widget.contextLimit : 4096;
    final ratio = (approxTokens / limit).clamp(0.0, 1.0);
    final ringColor = ratio > 0.85
        ? StrustTheme.danger
        : (ratio > 0.65 ? StrustTheme.warning : StrustTheme.accent);

    return Column(
      children: [
        // Sub-header inspired by Strata web chat toolbar
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
          decoration: const BoxDecoration(
            color: StrustTheme.surface,
            border: Border(bottom: BorderSide(color: StrustTheme.border)),
          ),
          child: Row(
            children: [
              TextButton.icon(
                style: TextButton.styleFrom(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                  visualDensity: VisualDensity.compact,
                ),
                onPressed: _openConversationsSheet,
                icon: const Icon(Icons.forum_outlined, size: 16),
                label: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 130),
                  child: Text(
                    widget.conversation.title,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 13),
                  ),
                ),
              ),
              const SizedBox(width: 4),
              if (approxTokens > 0)
                Tooltip(
                  message: l10n.contextTooltip(approxTokens, limit),
                  child: Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
                    decoration: BoxDecoration(
                      color: StrustTheme.surfaceElevated,
                      borderRadius: BorderRadius.circular(20),
                      border: Border.all(color: StrustTheme.border),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        SizedBox(
                          width: 12,
                          height: 12,
                          child: CircularProgressIndicator(
                            value: ratio,
                            strokeWidth: 2,
                            backgroundColor: StrustTheme.border,
                            valueColor:
                                AlwaysStoppedAnimation<Color>(ringColor),
                          ),
                        ),
                        const SizedBox(width: 5),
                        Text(
                          '~$approxTokens',
                          style: const TextStyle(
                            fontSize: 11,
                            fontFamily: 'monospace',
                            color: StrustTheme.textSecondary,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              const Spacer(),
              ActionChip(
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 4),
                label: Text(
                  widget.activeModel ?? l10n.selectModel,
                  style: const TextStyle(fontSize: 11.5),
                  overflow: TextOverflow.ellipsis,
                ),
                avatar: Icon(
                  Icons.memory,
                  size: 14,
                  color: widget.isConnected
                      ? StrustTheme.success
                      : StrustTheme.textMuted,
                ),
                onPressed: _openModelPicker,
              ),
              IconButton(
                tooltip: l10n.newChat,
                visualDensity: VisualDensity.compact,
                icon: const Icon(Icons.edit_square, size: 18),
                onPressed: widget.isStreaming ? null : widget.onNewConversation,
              ),
            ],
          ),
        ),

        // Message list
        Expanded(
          child: messages.isEmpty
              ? _EmptyChatView(
                  isConnected: widget.isConnected,
                  onConnect: widget.onOpenConnect,
                  onQuickPrompt: _submit,
                )
              : ListView.builder(
                  controller: _scrollCtrl,
                  padding: const EdgeInsets.fromLTRB(12, 12, 12, 8),
                  itemCount: messages.length,
                  itemBuilder: (context, i) {
                    final m = messages[i];
                    final isLast = i == messages.length - 1;
                    final isAssistant = m.role == 'assistant';
                    return _MessageBubble(
                      message: m,
                      showThinking: widget.sampling.showThinking,
                      isStreamingHere: isLast && isAssistant && widget.isStreaming,
                      canRegenerate:
                          isLast && isAssistant && !widget.isStreaming,
                      onRegenerate: widget.onRegenerate,
                      onDelete: () => widget.onDeleteMessage(i),
                    );
                  },
                ),
        ),

        // Composer
        SafeArea(
          top: false,
          child: Container(
            padding: const EdgeInsets.fromLTRB(10, 8, 10, 10),
            decoration: const BoxDecoration(
              color: StrustTheme.surface,
              border: Border(top: BorderSide(color: StrustTheme.border)),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                IconButton(
                  tooltip: l10n.responseSettings,
                  icon: const Icon(Icons.tune, size: 20),
                  color: StrustTheme.textSecondary,
                  onPressed: _openSamplingSheet,
                ),
                Expanded(
                  child: TextField(
                    controller: _promptCtrl,
                    minLines: 1,
                    maxLines: 5,
                    textInputAction: TextInputAction.send,
                    decoration: InputDecoration(
                      hintText: l10n.messageHint,
                    ),
                    onSubmitted: (_) => _submit(),
                  ),
                ),
                const SizedBox(width: 8),
                if (widget.isStreaming)
                  IconButton.filled(
                    style: IconButton.styleFrom(
                      backgroundColor: StrustTheme.danger,
                      foregroundColor: Colors.white,
                    ),
                    tooltip: l10n.stopGeneration,
                    onPressed: widget.onStop,
                    icon: const Icon(Icons.stop_rounded),
                  )
                else
                  IconButton.filled(
                    tooltip: l10n.sendMessage,
                    onPressed: () => _submit(),
                    icon: const Icon(Icons.arrow_upward_rounded),
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _EmptyChatView extends StatelessWidget {
  final bool isConnected;
  final VoidCallback onConnect;
  final ValueChanged<String> onQuickPrompt;

  const _EmptyChatView({
    required this.isConnected,
    required this.onConnect,
    required this.onQuickPrompt,
  });

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Container(
              width: 56,
              height: 56,
              decoration: BoxDecoration(
                color: StrustTheme.accentSoft,
                borderRadius: BorderRadius.circular(16),
                border: Border.all(
                  color: StrustTheme.accent.withValues(alpha: 0.4),
                ),
              ),
              child: const Icon(
                Icons.bolt_rounded,
                size: 30,
                color: StrustTheme.accent,
              ),
            ),
            const SizedBox(height: 14),
            Text(
              isConnected ? l10n.readyToChat : l10n.connectToServerTitle,
              style: Theme.of(context).textTheme.titleMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                  ),
            ),
            const SizedBox(height: 6),
            Text(
              isConnected ? l10n.readyToChatHint : l10n.connectToServerHint,
              textAlign: TextAlign.center,
              style: const TextStyle(
                fontSize: 13,
                color: StrustTheme.textSecondary,
              ),
            ),
            const SizedBox(height: 18),
            if (!isConnected)
              FilledButton.icon(
                onPressed: onConnect,
                icon: const Icon(Icons.qr_code_2),
                label: Text(l10n.openConnect),
              )
            else
              Wrap(
                spacing: 8,
                runSpacing: 8,
                alignment: WrapAlignment.center,
                children: [
                  for (final prompt in l10n.starterPrompts)
                    ActionChip(
                      label: Text(
                        prompt,
                        style: const TextStyle(fontSize: 12),
                      ),
                      onPressed: () => onQuickPrompt(prompt),
                    ),
                ],
              ),
          ],
        ),
      ),
    );
  }
}

class _MessageBubble extends StatelessWidget {
  final ChatMessage message;
  final bool showThinking;
  final bool isStreamingHere;
  final bool canRegenerate;
  final VoidCallback onRegenerate;
  final VoidCallback onDelete;

  const _MessageBubble({
    required this.message,
    required this.showThinking,
    required this.isStreamingHere,
    required this.canRegenerate,
    required this.onRegenerate,
    required this.onDelete,
  });

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final isUser = message.role == 'user';
    final maxWidth = MediaQuery.of(context).size.width * 0.88;

    return Align(
      alignment: isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxWidth),
        child: Container(
          margin: const EdgeInsets.symmetric(vertical: 5),
          padding: const EdgeInsets.fromLTRB(13, 10, 13, 8),
          decoration: BoxDecoration(
            color: isUser ? StrustTheme.accentSoft : StrustTheme.surface,
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: isUser
                  ? StrustTheme.accent.withValues(alpha: 0.45)
                  : StrustTheme.border,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (showThinking && message.reasoning.isNotEmpty)
                Container(
                  margin: const EdgeInsets.only(bottom: 8),
                  decoration: BoxDecoration(
                    color: StrustTheme.bg,
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: StrustTheme.border),
                  ),
                  child: Theme(
                    data: Theme.of(context)
                        .copyWith(dividerColor: Colors.transparent),
                    child: ExpansionTile(
                      dense: true,
                      tilePadding: const EdgeInsets.symmetric(horizontal: 10),
                      childrenPadding: const EdgeInsets.fromLTRB(10, 0, 10, 10),
                      leading: const Icon(
                        Icons.psychology_outlined,
                        size: 16,
                        color: StrustTheme.textSecondary,
                      ),
                      title: Text(
                        isStreamingHere && message.content.isEmpty
                            ? l10n.thinkingActive
                            : l10n.thinkingTitle,
                        style: const TextStyle(
                          fontSize: 12,
                          color: StrustTheme.textSecondary,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      children: [
                        SelectableText(
                          message.reasoning,
                          style: const TextStyle(
                            fontSize: 12,
                            height: 1.4,
                            color: StrustTheme.textSecondary,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              if (message.content.isEmpty && isStreamingHere)
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const SizedBox(
                      width: 12,
                      height: 12,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                    const SizedBox(width: 8),
                    Text(
                      l10n.generating,
                      style: const TextStyle(
                        fontSize: 13,
                        color: StrustTheme.textSecondary,
                      ),
                    ),
                  ],
                )
              else if (isUser)
                SelectableText(
                  message.content,
                  style: const TextStyle(
                    fontSize: 14.5,
                    height: 1.4,
                    color: StrustTheme.textPrimary,
                  ),
                )
              else
                MarkdownText(text: message.content),
              const SizedBox(height: 6),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (message.decodeTokS != null) ...[
                    Text(
                      '${message.decodeTokS!.toStringAsFixed(1)} tok/s',
                      style: const TextStyle(
                        fontSize: 10.5,
                        fontFamily: 'monospace',
                        color: StrustTheme.textMuted,
                      ),
                    ),
                    if (message.ttftMs != null)
                      Text(
                        ' · TTFT ${message.ttftMs!.round()} ms',
                        style: const TextStyle(
                          fontSize: 10.5,
                          fontFamily: 'monospace',
                          color: StrustTheme.textMuted,
                        ),
                      ),
                    const SizedBox(width: 8),
                  ],
                  _MiniIconButton(
                    icon: Icons.copy,
                    tooltip: l10n.copyMessage,
                    onTap: () {
                      Clipboard.setData(ClipboardData(text: message.content));
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(l10n.copiedToClipboard),
                          duration: const Duration(seconds: 1),
                        ),
                      );
                    },
                  ),
                  if (canRegenerate)
                    _MiniIconButton(
                      icon: Icons.refresh,
                      tooltip: l10n.regenerate,
                      onTap: onRegenerate,
                    ),
                  if (!isStreamingHere)
                    _MiniIconButton(
                      icon: Icons.delete_outline,
                      tooltip: l10n.delete,
                      onTap: onDelete,
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _MiniIconButton extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final VoidCallback onTap;

  const _MiniIconButton({
    required this.icon,
    required this.tooltip,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: InkWell(
        borderRadius: BorderRadius.circular(6),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(4),
          child: Icon(icon, size: 14, color: StrustTheme.textMuted),
        ),
      ),
    );
  }
}
