import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/app_strings.dart';
import '../models/chat_models.dart';
import '../theme/strust_theme.dart';
import '../widgets/image_picker_helper.dart';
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
  final bool visionSupported;
  final void Function(String text, {List<ChatAttachment> attachments}) onSend;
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
    this.visionSupported = false,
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
  final List<ChatAttachment> _pendingAttachments = [];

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
    if (widget.isStreaming) return;
    if (text.isEmpty && _pendingAttachments.isEmpty) return;

    final attachments = preset == null
        ? List<ChatAttachment>.of(_pendingAttachments)
        : const <ChatAttachment>[];
    if (preset == null) {
      _promptCtrl.clear();
      if (_pendingAttachments.isNotEmpty) {
        setState(() => _pendingAttachments.clear());
      }
    }
    widget.onSend(text, attachments: attachments);
  }

  Future<void> _pickImage() async {
    if (widget.isStreaming) return;
    final att = await pickImageAttachment(context);
    if (!mounted || att == null) return;
    setState(() => _pendingAttachments.add(att));
  }

  void _showVisionDisabledHint() {
    final l10n = context.l10n;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(l10n.visionDisabledHint)),
    );
  }

  void _exportMarkdown() {
    final l10n = context.l10n;
    final md = widget.conversation.toMarkdown();
    Clipboard.setData(ClipboardData(text: md));
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(l10n.markdownCopied)),
    );
  }

  void _openHistoryOrSheet() {
    final scaffold = Scaffold.maybeOf(context);
    if (scaffold != null && scaffold.hasDrawer) {
      scaffold.openDrawer();
      return;
    }
    _openConversationsSheetFallback();
  }

  void _openConversationsSheetFallback() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (ctx) {
        final l10n = context.l10n;
        final scheme = Theme.of(ctx).colorScheme;
        return SafeArea(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight: MediaQuery.of(ctx).size.height * 0.65,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(20, 4, 14, 8),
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
                          icon:
                              const Icon(Icons.description_outlined, size: 19),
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
                Flexible(
                  child: ListView.builder(
                    shrinkWrap: true,
                    padding: const EdgeInsets.symmetric(horizontal: 12),
                    itemCount: widget.conversations.length,
                    itemBuilder: (_, i) {
                      final conv = widget.conversations[i];
                      final active = conv.id == widget.conversation.id;
                      return ListTile(
                        shape: const StadiumBorder(),
                        selected: active,
                        selectedTileColor: scheme.secondaryContainer,
                        leading: Icon(
                          active
                              ? Icons.chat_bubble
                              : Icons.chat_bubble_outline,
                          size: 18,
                          color: active
                              ? scheme.onSecondaryContainer
                              : scheme.onSurfaceVariant,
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
                          style: TextStyle(
                            fontSize: 11,
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                        trailing: widget.conversations.length > 1
                            ? IconButton(
                                icon:
                                    const Icon(Icons.delete_outline, size: 18),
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
        final scheme = Theme.of(ctx).colorScheme;
        return SafeArea(
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.fromLTRB(12, 4, 12, 16),
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 4, 12, 10),
                child: Text(
                  l10n.selectModel,
                  style: Theme.of(ctx).textTheme.titleMedium?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
              ),
              for (final m in widget.models)
                ListTile(
                  shape: const StadiumBorder(),
                  selected: m == widget.activeModel,
                  selectedTileColor: scheme.secondaryContainer,
                  leading: Icon(
                    m == widget.activeModel
                        ? Icons.radio_button_checked
                        : Icons.radio_button_off,
                    color: m == widget.activeModel
                        ? scheme.onSecondaryContainer
                        : scheme.onSurfaceVariant,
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
    final scheme = Theme.of(context).colorScheme;
    final messages = widget.conversation.messages;
    final approxTokens = widget.conversation.estimatedTokens;
    final limit = widget.contextLimit > 0 ? widget.contextLimit : 4096;
    final ratio = (approxTokens / limit).clamp(0.0, 1.0);
    final ringColor = ratio > 0.85
        ? StrustTheme.danger(scheme)
        : (ratio > 0.65 ? StrustTheme.warning(scheme) : scheme.primary);

    return Column(
      children: [
        // Clean borderless tonal toolbar
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 4, 12, 6),
          child: Row(
            children: [
              Material(
                color: scheme.surfaceContainerHigh,
                borderRadius: BorderRadius.circular(20),
                clipBehavior: Clip.antiAlias,
                child: InkWell(
                  onTap: _openHistoryOrSheet,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 7,
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(
                          Icons.forum_outlined,
                          size: 16,
                          color: scheme.primary,
                        ),
                        const SizedBox(width: 6),
                        ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 130),
                          child: Text(
                            widget.conversation.title,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 13,
                              fontWeight: FontWeight.w500,
                              color: scheme.onSurface,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6),
              if (approxTokens > 0)
                Tooltip(
                  message: l10n.contextTooltip(approxTokens, limit),
                  child: Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 9, vertical: 5),
                    decoration: BoxDecoration(
                      color: scheme.surfaceContainerHigh,
                      borderRadius: BorderRadius.circular(20),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        SizedBox(
                          width: 12,
                          height: 12,
                          child: CircularProgressIndicator(
                            value: ratio,
                            strokeWidth: 2.2,
                            backgroundColor: scheme.surfaceContainerHighest,
                            valueColor:
                                AlwaysStoppedAnimation<Color>(ringColor),
                          ),
                        ),
                        const SizedBox(width: 5),
                        Text(
                          '~$approxTokens',
                          style: TextStyle(
                            fontSize: 11,
                            fontFamily: 'monospace',
                            color: scheme.onSurfaceVariant,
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
                      ? StrustTheme.success(scheme)
                      : scheme.onSurfaceVariant,
                ),
                onPressed: _openModelPicker,
              ),
              IconButton(
                tooltip: l10n.newChat,
                visualDensity: VisualDensity.compact,
                icon: const Icon(Icons.edit_square, size: 19),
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
                  padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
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

        // Floating pill composer sitting cleanly above the floating nav bar
        SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 6, 16, 6),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (_pendingAttachments.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: SizedBox(
                      height: 76,
                      child: ListView.separated(
                        scrollDirection: Axis.horizontal,
                        itemCount: _pendingAttachments.length,
                        separatorBuilder: (_, _) => const SizedBox(width: 8),
                        itemBuilder: (ctx, idx) {
                          final att = _pendingAttachments[idx];
                          return _AttachmentThumbnail(
                            attachment: att,
                            onRemove: () => setState(
                              () => _pendingAttachments.removeAt(idx),
                            ),
                          );
                        },
                      ),
                    ),
                  ),
                Material(
                  color: scheme.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(28),
                  elevation: 0,
                  child: Padding(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        IconButton(
                          tooltip: l10n.responseSettings,
                          icon: const Icon(Icons.tune, size: 20),
                          color: scheme.onSurfaceVariant,
                          onPressed: _openSamplingSheet,
                        ),
                        Tooltip(
                          message: widget.visionSupported
                              ? l10n.attachImage
                              : l10n.visionDisabledHint,
                          child: IconButton(
                            icon: const Icon(
                              Icons.add_photo_alternate_outlined,
                              size: 21,
                            ),
                            color: widget.visionSupported
                                ? scheme.primary
                                : scheme.onSurfaceVariant
                                    .withValues(alpha: 0.45),
                            onPressed: widget.visionSupported
                                ? _pickImage
                                : _showVisionDisabledHint,
                          ),
                        ),
                        Expanded(
                          child: TextField(
                            controller: _promptCtrl,
                            minLines: 1,
                            maxLines: 5,
                            textInputAction: TextInputAction.send,
                            decoration: InputDecoration(
                              hintText: _pendingAttachments.isNotEmpty
                                  ? l10n.addCaptionHint
                                  : l10n.messageHint,
                              filled: false,
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              focusedBorder: InputBorder.none,
                              contentPadding: const EdgeInsets.symmetric(
                                horizontal: 6,
                                vertical: 10,
                              ),
                            ),
                            onSubmitted: (_) => _submit(),
                          ),
                        ),
                        const SizedBox(width: 4),
                        Padding(
                          padding: const EdgeInsets.only(bottom: 2, right: 2),
                          child: widget.isStreaming
                              ? IconButton.filled(
                                  style: IconButton.styleFrom(
                                    backgroundColor: scheme.error,
                                    foregroundColor: scheme.onError,
                                  ),
                                  tooltip: l10n.stopGeneration,
                                  onPressed: widget.onStop,
                                  icon: const Icon(Icons.stop_rounded),
                                )
                              : IconButton.filled(
                                  tooltip: l10n.sendMessage,
                                  onPressed: () => _submit(),
                                  icon: const Icon(Icons.arrow_upward_rounded),
                                ),
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _AttachmentThumbnail extends StatelessWidget {
  final ChatAttachment attachment;
  final VoidCallback onRemove;

  const _AttachmentThumbnail({
    required this.attachment,
    required this.onRemove,
  });

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    Uint8List? bytes;
    try {
      bytes = base64Decode(attachment.base64Data);
    } catch (_) {}

    return Stack(
      clipBehavior: Clip.none,
      children: [
        ClipRRect(
          borderRadius: BorderRadius.circular(18),
          child: Container(
            width: 72,
            height: 72,
            color: scheme.surfaceContainerHighest,
            child: bytes != null && bytes.isNotEmpty
                ? Image.memory(
                    bytes,
                    fit: BoxFit.cover,
                    errorBuilder: (_, _, _) => Center(
                      child: Icon(
                        Icons.image_outlined,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                  )
                : Center(
                    child: Icon(
                      Icons.image_outlined,
                      color: scheme.onSurfaceVariant,
                    ),
                  ),
          ),
        ),
        Positioned(
          top: -4,
          right: -4,
          child: Material(
            color: scheme.secondaryContainer,
            shape: const CircleBorder(),
            elevation: 1,
            child: InkWell(
              customBorder: const CircleBorder(),
              onTap: onRemove,
              child: Tooltip(
                message: l10n.removeAttachment,
                child: Padding(
                  padding: const EdgeInsets.all(4),
                  child: Icon(
                    Icons.close,
                    size: 14,
                    color: scheme.onSecondaryContainer,
                  ),
                ),
              ),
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
    final scheme = Theme.of(context).colorScheme;
    final isDark = scheme.brightness == Brightness.dark;
    final cardColor =
        isDark ? scheme.surfaceContainerHigh : scheme.surfaceContainer;

    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              l10n.greetingHello,
              style: Theme.of(context).textTheme.displaySmall?.copyWith(
                    fontSize: 34,
                    fontWeight: FontWeight.w700,
                    letterSpacing: -0.8,
                    color: scheme.primary,
                  ),
            ),
            const SizedBox(height: 6),
            Text(
              isConnected ? l10n.readyToChat : l10n.connectToServerTitle,
              style: Theme.of(context).textTheme.titleMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                    color: scheme.onSurface,
                  ),
            ),
            const SizedBox(height: 6),
            Text(
              isConnected ? l10n.readyToChatHint : l10n.connectToServerHint,
              textAlign: TextAlign.center,
              style: TextStyle(
                fontSize: 13.5,
                color: scheme.onSurfaceVariant,
                height: 1.4,
              ),
            ),
            const SizedBox(height: 22),
            if (!isConnected)
              FilledButton.icon(
                onPressed: onConnect,
                icon: const Icon(Icons.qr_code_2),
                label: Text(l10n.openConnect),
              )
            else
              Wrap(
                spacing: 10,
                runSpacing: 10,
                alignment: WrapAlignment.center,
                children: [
                  for (final prompt in l10n.starterPrompts)
                    Material(
                      color: cardColor,
                      borderRadius: BorderRadius.circular(22),
                      clipBehavior: Clip.antiAlias,
                      child: InkWell(
                        onTap: () => onQuickPrompt(prompt),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 16,
                            vertical: 12,
                          ),
                          child: Text(
                            prompt,
                            style: TextStyle(
                              fontSize: 13,
                              fontWeight: FontWeight.w500,
                              color: scheme.onSurface,
                            ),
                          ),
                        ),
                      ),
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

  void _previewImage(BuildContext context, ChatAttachment att, Uint8List bytes) {
    final l10n = context.l10n;
    showDialog<void>(
      context: context,
      builder: (ctx) => Dialog(
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      att.name.isNotEmpty ? att.name : l10n.imagePreviewTitle,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                  ),
                  IconButton(
                    icon: const Icon(Icons.close),
                    onPressed: () => Navigator.of(ctx).pop(),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: MediaQuery.of(ctx).size.height * 0.65,
                ),
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(18),
                  child: Image.memory(bytes, fit: BoxFit.contain),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    final isUser = message.role == 'user';
    final maxWidth = MediaQuery.of(context).size.width * 0.88;

    final userRadius = const BorderRadius.only(
      topLeft: Radius.circular(24),
      topRight: Radius.circular(24),
      bottomLeft: Radius.circular(24),
      bottomRight: Radius.circular(6),
    );
    final assistantRadius = BorderRadius.circular(24);

    return Align(
      alignment: isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxWidth),
        child: Container(
          margin: const EdgeInsets.symmetric(vertical: 6),
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 10),
          decoration: BoxDecoration(
            color: isUser
                ? scheme.primaryContainer
                : scheme.surfaceContainerLow,
            borderRadius: isUser ? userRadius : assistantRadius,
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (message.attachments.isNotEmpty) ...[
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    for (final att in message.attachments)
                      _BubbleImage(
                        attachment: att,
                        onTap: (bytes) => _previewImage(context, att, bytes),
                      ),
                  ],
                ),
                if (message.content.isNotEmpty) const SizedBox(height: 8),
              ],
              if (showThinking && message.reasoning.isNotEmpty)
                Container(
                  margin: const EdgeInsets.only(bottom: 8),
                  decoration: BoxDecoration(
                    color: scheme.surfaceContainer,
                    borderRadius: BorderRadius.circular(18),
                  ),
                  child: Theme(
                    data: Theme.of(context)
                        .copyWith(dividerColor: Colors.transparent),
                    child: ExpansionTile(
                      dense: true,
                      tilePadding: const EdgeInsets.symmetric(horizontal: 12),
                      childrenPadding:
                          const EdgeInsets.fromLTRB(12, 0, 12, 12),
                      leading: Icon(
                        Icons.psychology_outlined,
                        size: 16,
                        color: scheme.onSurfaceVariant,
                      ),
                      title: Text(
                        isStreamingHere && message.content.isEmpty
                            ? l10n.thinkingActive
                            : l10n.thinkingTitle,
                        style: TextStyle(
                          fontSize: 12,
                          color: scheme.onSurfaceVariant,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      children: [
                        SelectableText(
                          message.reasoning,
                          style: TextStyle(
                            fontSize: 12,
                            height: 1.4,
                            color: scheme.onSurfaceVariant,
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
                      style: TextStyle(
                        fontSize: 13,
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                )
              else if (isUser && message.content.isNotEmpty)
                SelectableText(
                  message.content,
                  style: TextStyle(
                    fontSize: 14.5,
                    height: 1.45,
                    color: scheme.onPrimaryContainer,
                  ),
                )
              else if (!isUser)
                MarkdownText(text: message.content),
              const SizedBox(height: 6),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (message.decodeTokS != null) ...[
                    Text(
                      '${message.decodeTokS!.toStringAsFixed(1)} tok/s',
                      style: TextStyle(
                        fontSize: 10.5,
                        fontFamily: 'monospace',
                        color: scheme.onSurfaceVariant,
                      ),
                    ),
                    if (message.ttftMs != null)
                      Text(
                        ' · TTFT ${message.ttftMs!.round()} ms',
                        style: TextStyle(
                          fontSize: 10.5,
                          fontFamily: 'monospace',
                          color: scheme.onSurfaceVariant,
                        ),
                      ),
                    const SizedBox(width: 8),
                  ],
                  _MiniIconButton(
                    icon: Icons.copy,
                    tooltip: l10n.copyMessage,
                    color: isUser
                        ? scheme.onPrimaryContainer.withValues(alpha: 0.75)
                        : scheme.onSurfaceVariant,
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
                      color: scheme.onSurfaceVariant,
                      onTap: onRegenerate,
                    ),
                  if (!isStreamingHere)
                    _MiniIconButton(
                      icon: Icons.delete_outline,
                      tooltip: l10n.delete,
                      color: isUser
                          ? scheme.onPrimaryContainer.withValues(alpha: 0.75)
                          : scheme.onSurfaceVariant,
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

class _BubbleImage extends StatelessWidget {
  final ChatAttachment attachment;
  final void Function(Uint8List bytes) onTap;

  const _BubbleImage({
    required this.attachment,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    Uint8List? bytes;
    try {
      bytes = base64Decode(attachment.base64Data);
    } catch (_) {}

    if (bytes == null || bytes.isEmpty) {
      return Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
        decoration: BoxDecoration(
          color: scheme.surface.withValues(alpha: 0.45),
          borderRadius: BorderRadius.circular(14),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              Icons.image_outlined,
              size: 16,
              color: scheme.onPrimaryContainer,
            ),
            const SizedBox(width: 6),
            Text(
              attachment.name,
              style: TextStyle(fontSize: 12, color: scheme.onPrimaryContainer),
            ),
          ],
        ),
      );
    }

    final decoded = bytes;
    return GestureDetector(
      onTap: () => onTap(decoded),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(18),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 160, maxHeight: 160),
          child: Image.memory(
            decoded,
            fit: BoxFit.cover,
            errorBuilder: (_, _, _) => Container(
              width: 96,
              height: 72,
              color: scheme.surfaceContainerHighest,
              child: Icon(
                Icons.broken_image_outlined,
                color: scheme.onSurfaceVariant,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _MiniIconButton extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final Color color;
  final VoidCallback onTap;

  const _MiniIconButton({
    required this.icon,
    required this.tooltip,
    required this.color,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(4),
          child: Icon(icon, size: 14, color: color),
        ),
      ),
    );
  }
}
