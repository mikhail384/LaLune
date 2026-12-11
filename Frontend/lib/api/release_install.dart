// SPDX-License-Identifier: Apache-2.0

import 'dart:ffi';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';

import '../models/update_info.dart';

class ReleaseInstall {
  static const _native = MethodChannel('com.lalune/native');

  static Future<ReleaseAsset?> select(UpdateInfo update) async {
    final abi = Abi.current();
    String? name;
    if (Platform.isAndroid) {
      name = 'LaLune-Android.apk';
    } else if (abi == Abi.windowsX64) {
      name = 'LaLune-Windows.zip';
    } else if (abi == Abi.macosArm64) {
      name = 'LaLune-macOS.zip';
    } else if (abi == Abi.linuxX64 || abi == Abi.linuxArm64) {
      final arm = abi == Abi.linuxArm64;
      final executable = File(Platform.resolvedExecutable);
      if (executable.path == '/usr/lib/lalune/app/LaLune') {
        final deb = await Process.run('sh', [
          '-c',
          'command -v dpkg-query >/dev/null && dpkg-query -W lalune',
        ]);
        name =
            deb.exitCode == 0
                ? 'LaLune-linux-${arm ? 'arm64' : 'amd64'}.deb'
                : 'LaLune-linux-${arm ? 'aarch64' : 'x86_64'}.rpm';
      } else {
        name = arm ? 'LaLune-Linux-arm64.zip' : 'LaLune-Linux.zip';
      }
    }
    final backend = _backendName(name);
    return backend == null || update.assets.containsKey(backend)
        ? update.assets[name]
        : null;
  }

  static String? _backendName(String? asset) => switch (asset) {
    'LaLune-Windows.zip' => 'Backend-Windows.zip',
    'LaLune-Linux.zip' => 'Backend-Linux.zip',
    'LaLune-Linux-arm64.zip' => 'Backend-Linux-arm64.zip',
    _ => null,
  };

  static Future<void> install(
    ReleaseAsset asset,
    Map<String, ReleaseAsset> assets,
    void Function(String, double?) progress,
  ) async {
    final cache = await getTemporaryDirectory();
    final work =
        Platform.isAndroid
            ? await Directory(
              '${cache.path}/lalune-updates',
            ).create(recursive: true)
            : cache;
    final dir = await work.createTemp('lalune-release-');
    final client =
        HttpClient()..connectionTimeout = const Duration(seconds: 20);
    var handedOff = false;
    try {
      final frontend = await _download(
        client,
        dir,
        asset,
        'Скачивание приложения',
        progress,
      );
      final backendName = _backendName(asset.name);
      final backend =
          backendName == null
              ? null
              : await _download(
                client,
                dir,
                assets[backendName]!,
                'Скачивание сетевого модуля',
                progress,
              );
      progress('Запуск установки', null);
      if (Platform.isAndroid) {
        await _native.invokeMethod<void>('installUpdate', {
          'path': frontend.path,
        });
      } else if (asset.name.endsWith('.deb') || asset.name.endsWith('.rpm')) {
        final result = await Process.run('/usr/bin/pkexec', [
          if (asset.name.endsWith('.deb')) ...[
            '/usr/bin/apt-get',
            'install',
            '-y',
            '--reinstall',
          ] else ...[
            '/usr/bin/rpm',
            '-U',
            '--replacepkgs',
          ],
          frontend.path,
        ]);
        if (result.exitCode != 0) {
          throw StateError('Менеджер пакетов не установил обновление');
        }
        final script = await _writeHelper(dir, windows: false);
        await Process.start('/bin/bash', [
          script.path,
          '$pid',
          '',
          '',
          '',
          dir.path,
          'package',
          '',
          '',
        ], mode: ProcessStartMode.detached);
        await _stopBackend();
        exit(0);
      } else {
        await _stageDesktop(frontend, backend, dir);
      }
      handedOff = true;
    } finally {
      client.close(force: true);
      if (!handedOff && await dir.exists()) await dir.delete(recursive: true);
    }
  }

  static Future<File> _download(
    HttpClient client,
    Directory dir,
    ReleaseAsset asset,
    String status,
    void Function(String, double?) progress,
  ) async {
    final file = File('${dir.path}/${asset.name}');
    progress(status, 0);
    final request = await client.getUrl(asset.url);
    request.followRedirects = false;
    var response = await request.close().timeout(const Duration(seconds: 30));
    if (response.isRedirect) {
      final location = response.headers.value(HttpHeaders.locationHeader);
      final redirect = location == null ? null : Uri.tryParse(location);
      if (redirect == null ||
          redirect.scheme != 'https' ||
          redirect.host != 'release-assets.githubusercontent.com' ||
          redirect.userInfo.isNotEmpty ||
          redirect.port != 443) {
        throw const FormatException('Недопустимый адрес загрузки');
      }
      await response.drain<void>().timeout(const Duration(seconds: 30));
      final download = await client.getUrl(redirect);
      download.followRedirects = false;
      response = await download.close().timeout(const Duration(seconds: 30));
    }
    if (response.statusCode != HttpStatus.ok) {
      throw HttpException('GitHub: HTTP ${response.statusCode}');
    }

    final output = file.openWrite();
    var received = 0;
    try {
      await output.addStream(
        response.timeout(const Duration(seconds: 30)).map((chunk) {
          received += chunk.length;
          if (received > asset.size) {
            throw const FormatException('Размер файла превышает ожидаемый');
          }
          progress(status, received / asset.size);
          return chunk;
        }),
      );
    } finally {
      await output.close();
    }
    progress('Проверка обновления', null);
    if (received != asset.size ||
        (await sha256.bind(file.openRead()).first).toString() != asset.sha256) {
      throw const FormatException('Контрольная сумма обновления не совпала');
    }

    return file;
  }

  static Future<void> _stopBackend() async {
    final client = HttpClient();
    try {
      await (() async {
        final request = await client.post('127.0.0.1', 1062, '/shutdown');
        final response = await request.close();
        await response.drain<void>();
      })().timeout(const Duration(seconds: 3));
    } catch (_) {
      // The local backend may already have stopped.
    } finally {
      client.close(force: true);
    }
  }

  static Future<void> _stageDesktop(
    File archive,
    File? backend,
    Directory work,
  ) async {
    final exe = File(Platform.resolvedExecutable);
    final target = Platform.isMacOS ? exe.parent.parent.parent : exe.parent;
    final parent = target.parent;
    final home = Platform.environment[Platform.isWindows ? 'APPDATA' : 'HOME'];
    if (backend != null && (home == null || home.isEmpty)) {
      throw StateError('Не найдена папка данных LaLune');
    }
    if (!Platform.isMacOS &&
        (target.path == parent.path ||
            !await Directory('${target.path}/data/flutter_assets').exists())) {
      throw StateError('Запустите LaLune из отдельной папки приложения');
    }
    final staging = await parent.createTemp('.lalune-update-');
    try {
      if (Platform.isMacOS && !target.path.endsWith('.app')) {
        throw StateError('Запустите LaLune из установленного приложения');
      }
      final extract =
          Platform.isMacOS
              ? await Process.run('/usr/bin/ditto', [
                '-x',
                '-k',
                archive.path,
                staging.path,
              ])
              : Platform.isWindows
              ? await Process.run(_windowsTool('tar.exe'), [
                '-xf',
                archive.path,
                '-C',
                staging.path,
              ])
              : await Process.run('/usr/bin/unzip', [
                '-q',
                archive.path,
                '-d',
                staging.path,
              ]);
      if (extract.exitCode != 0) {
        throw StateError('Не удалось распаковать обновление');
      }

      var backendPath = '';
      if (backend != null) {
        final backendDir = await Directory('${work.path}/backend').create();
        final windows = Platform.isWindows;
        final unpack =
            windows
                ? await Process.run(_windowsTool('tar.exe'), [
                  '-xf',
                  backend.path,
                  '-C',
                  backendDir.path,
                ])
                : await Process.run('/usr/bin/unzip', [
                  '-q',
                  backend.path,
                  '-d',
                  backendDir.path,
                ]);
        final binary = File(
          '${backendDir.path}/LaLuneManager${windows ? '.exe' : ''}',
        );
        if (unpack.exitCode != 0 || !await binary.exists()) {
          throw const FormatException('Некорректный пакет сетевого модуля');
        }
        backendPath = binary.path;
      }

      final String payload;
      if (Platform.isMacOS) {
        final bundles =
            await staging
                .list()
                .where(
                  (entry) => entry is Directory && entry.path.endsWith('.app'),
                )
                .toList();
        if (bundles.length != 1 ||
            !await File(
              '${bundles.single.path}/Contents/Info.plist',
            ).exists()) {
          throw const FormatException('Некорректный пакет macOS');
        }
        payload = bundles.single.path;
        final verified = await Process.run('/usr/bin/codesign', [
          '--verify',
          '--deep',
          '--strict',
          payload,
        ]);
        if (verified.exitCode != 0) {
          throw const FormatException(
            'Подпись приложения macOS не прошла проверку',
          );
        }
      } else {
        final name = Platform.isWindows ? 'LaLune.exe' : 'LaLune';
        if (!await File('${staging.path}/$name').exists() ||
            !await Directory('${staging.path}/data').exists()) {
          throw const FormatException('Некорректный пакет LaLune');
        }
        payload = staging.path;
      }

      final windows = Platform.isWindows;
      final script = await _writeHelper(work, windows: windows);
      final args = [
        '$pid',
        target.path,
        payload,
        exe.path,
        work.path,
        Platform.isMacOS ? 'macos' : 'portable',
        backendPath,
        if (backend != null)
          '$home/.la-lune/LaLuneManager${windows ? '.exe' : ''}'
        else
          '',
      ];
      await Process.start(
        windows
            ? _windowsTool(r'WindowsPowerShell\v1.0\powershell.exe')
            : '/bin/bash',
        windows
            ? [
              '-NoProfile',
              '-ExecutionPolicy',
              'Bypass',
              '-File',
              script.path,
              ...args,
            ]
            : [script.path, ...args],
        workingDirectory: work.parent.path,
        mode: ProcessStartMode.detached,
      );
    } catch (_) {
      await staging.delete(recursive: true);
      rethrow;
    }
    await _stopBackend();
    exit(0);
  }

  static Future<File> _writeHelper(
    Directory work, {
    required bool windows,
  }) async {
    final name = windows ? 'apply.ps1' : 'apply.sh';
    return File(
      '${work.path}/$name',
    ).writeAsString(await rootBundle.loadString('updater/$name'));
  }

  static String _windowsTool(String name) =>
      '${Platform.environment['SystemRoot'] ?? r'C:\Windows'}\\System32\\$name';
}
