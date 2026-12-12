// SPDX-License-Identifier: Apache-2.0

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/server_ssh_install.dart';

class ServerInstallState {
  const ServerInstallState({
    this.running = false,
    this.percent = 0,
    this.status = '',
    this.result,
    this.error,
    this.logs = const [],
  });

  final bool running;
  final int percent;
  final String status;
  final ServerInstallResult? result;
  final String? error;
  final List<String> logs;
}

final serverInstallJobProvider =
    StateNotifierProvider<ServerInstallJob, ServerInstallState>(
      (_) => ServerInstallJob(),
    );

class ServerInstallJob extends StateNotifier<ServerInstallState> {
  ServerInstallJob() : super(const ServerInstallState());

  static const _native = MethodChannel('com.lalune/native');
  bool get _android =>
      defaultTargetPlatform == TargetPlatform.android && !kIsWeb;

  Future<ServerInstallResult?> run(
    Future<ServerInstallResult> Function(void Function(String, int?)) install,
  ) async {
    if (state.running) return null;
    state = const ServerInstallState(running: true, status: 'Подготовка');
    var foregroundStarted = false;
    try {
      if (_android) {
        await _native.invokeMethod<void>('startServerInstallForeground');
        foregroundStarted = true;
      }
      final result = await install(_report);
      final message = result.updated ? 'Сервер обновлён' : 'Сервер установлен';
      _report(message, 100);
      state = ServerInstallState(
        percent: 100,
        status: message,
        result: result,
        logs: state.logs,
      );
      return result;
    } catch (error) {
      final message = switch (error) {
        FormatException() => 'Проверь формат SSH-ключа и его пароль.',
        StateError(:final message) => message,
        PlatformException(:final message) =>
          message ?? 'Не удалось запустить установку.',
        _ => 'SSH-подключение или установка прервались.',
      };
      _report('Ошибка установки: $message', null);
      state = ServerInstallState(
        percent: state.percent,
        status: 'Ошибка установки',
        error: message,
        logs: state.logs,
      );
      return null;
    } finally {
      if (foregroundStarted) {
        await _notification('finishServerInstallForeground');
      }
    }
  }

  void _report(String message, int? percent) {
    final previous = state;
    final next =
        percent == null || percent < previous.percent
            ? previous.percent
            : percent;
    final logs = [...previous.logs, '[Установка сервера] $message'];
    if (logs.length > 500) logs.removeAt(0);
    state = ServerInstallState(
      running: true,
      percent: next,
      status: percent == null ? previous.status : message,
      logs: logs,
    );
    if (_android && percent != null && next != previous.percent) {
      unawaited(_notification('updateServerInstallForeground'));
    }
  }

  Future<void> _notification(String method) async {
    try {
      await _native.invokeMethod<void>(method, {
        'percent': state.percent,
        'status': state.status,
      });
    } on PlatformException {
      // An unavailable notification does not affect the SSH job.
    } on MissingPluginException {
      // The Flutter preview can run on a host without the Android service.
    }
  }

  void clearLogs() {
    state = ServerInstallState(
      running: state.running,
      percent: state.percent,
      status: state.status,
      error: state.error,
      result: state.result,
    );
  }
}
