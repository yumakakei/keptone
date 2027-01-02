<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

このファイルは README.md の日本語版で，Keptone の一部です．SPDX の行は，著作権者とライセンスを REUSE 仕様の機械可読な形式で示しています．ライセンスは GNU Affero General Public License バージョン 3 またはそれ以降のバージョン（LICENSES/AGPL-3.0-or-later.txt）です．
-->

# Keptone
開発中の 6 オペレーター FM シンセサイザープラグインです．ハードウェアの制約がない今，DX シリーズをプラグインとして作ったらどのようなものになるかを考えるプロジェクトです．特定のハードウェアを模倣することはなく，対象を DX7 に限ることもありませんが，DX シリーズの「きれいな」音から外れることはありません．Yamaha DX7 のパッチを読み込んで演奏や編集ができ，その音を「理想 DX7」として計算します．つまり，パッチのパラメーターが表す連続時間の信号を，ホストのサンプルレートで binary64 を用いて求め，エイリアシングを抑え，1983 年のハードウェアに由来する量子化とノイズを取り除きます．CLAP，VST3，AUv2 に対応し，どの形式も，その ABI に合わせて Rust で実装します．Linux，Windows，macOS を対象としています．

[English](README.md) | 日本語

![設計中のエディター（既定のテーマ）．中央にアルゴリズムのグラフ，右のインスペクターに選択中のオペレーター，その下にオペレーターごとの行，最下部に出力のスコープとスペクトラムを表示しています](docs/mockups/editor-membrane.png)

*設計中のエディターです（[docs/UI.md](docs/UI.md)，[docs/mockups/](docs/mockups/README.md)）．まだ実装していません．*

## 目指すもの

- **パッチの意味に忠実．** DX7 のパッチが持つエンベロープ，キーボードスケーリング，モジュレーション，フィードバック，アルゴリズムは，そのまま保たれます．DX7 の法則とテーブルは残し，ハードウェアに由来するアーティファクトは取り除きます．具体的には，12 ビット DAC，log-sine ROM と指数 ROM による量子化，クロックごとに加わるエンベロープの増分，有限長の位相アキュムレーター，49,096 Hz でのサンプリングとそれによるエイリアシングです（[docs/MATH.md §15](docs/math/15-removed.md)）．
- **クリーンな出力．** 折り返しは生じません．出力の各サンプルは，法則が連続時間で定める信号を，低域通過フィルターの応答とともに積分した値です．そのため，サンプルレートや変調の深さによらず，エイリアシングの生じる余地がありません（MATH §10，§11）．残るのは binary64 の丸め誤差と MIDI コントローラーの段だけで，どちらも上限を求め，測定しています．
- **フィードバックを方程式として解く．** ループゲインが 1 未満であれば，DX7 の遅延を含むフィードバックループは，サンプルレートを上げるにつれてケプラー方程式 Θ − β sin Θ = Φ の解に近づきます．Tomisawa の特許（[US 4,249,447](https://patents.google.com/patent/US4249447A/en)）は，オペレーターをまさにこの形で記述しています．Keptone は，信号の値が必要なすべての時刻で，この方程式を解きます．ゲインが 1 以上の場合は，遅延のない極限が存在しません．そこで，1 の少し手前から，フィードバックする信号を実機のループと同じ時間だけ遅らせます．この時間は，どのサンプルレートでも変わりません（MATH §9）．Keptone という名前は，Kepler と tone を合わせたものです．
- **自由．** 挙動を変える選択はすべて設定として用意し，既定値を文書に明記しています（MATH §17）．ボイス数，オペレーター数，出力フィルターの長さ，テーブルサイズには，メモリ以外の上限がありません．
- **DX7 の同系機．** DX1，TX7，DX7II，DX7s，TX802 が DX7 に加えたもの，つまり 2 つのボイスのレイヤーとスプリット，ボイスごとのファンクションデータ，ボイスのサプリメント，パフォーマンス，パン，マイクロチューニング，フラクショナルスケーリング，より多くのトーンジェネレーターも，Keptone 自身の機能として備えます．Keptone が実機を再現することは決してありません．ユーザーが設定した数のパートを鳴らし，各機種のデータはそれらのパートに読み込みます（[docs/DESIGN.md](docs/DESIGN.md) §6.4）．
- **安全でリアルタイム．** パッチファイル，SysEx，ホストが保存した状態，チューニングファイルは，どのようなバイト列に対しても値またはエラーを返すパーサーで，型付きの値に変換します．そのため，悪意のある入力であっても，メモリ安全性の破壊，オーディオスレッドでのパニック，非有限の出力を引き起こすことはありません．オーディオスレッドでは，メモリの確保と解放，ロック待ち，システムコールを一切行いません．
- **正確．** 各カーネルは，高精度の参照値に対して明示した誤差の上限（accuracy contract）を満たします．この上限は，どの形式で計算する場合も，またホストが時間をどのようなブロックに区切る場合も変わりません（MATH §0）．

## 現状

計画（[docs/DESIGN.md](docs/DESIGN.md) §16）のマイルストーン M0 から M6b までが完了しました．Keptone は，CLAP プラグインと VST3 プラグイン，そして macOS では Audio Unit としてビルドできます（方法は[ビルドとテスト](#ビルドとテスト)を参照してください）．専用のエディターは，まだありません．`keptone-tools render`（DESIGN §11.5）を使うと，パッチのノートをオフラインでレンダリングすることもできます．

- **M0**：ワークスペース．プロジェクトの lint 設定を適用した 13 のクレート，ツールチェーン，Windows・Ubuntu・macOS での CI，そして仕様．
- **M1**：`keptone-math`．turn 単位で表した位相の正弦と余弦，2 を底とする指数関数，sinc，ケプラー方程式のソルバー．CORE-MATH の正しく丸められた関数や mpmath と比較してテストしています．
- **M2**：`keptone-model`．DX7 とその同系機のデータ（数値はすべて，任意の有限な binary64 の値をとれます）．それらのシステムエクスクルーシブメッセージ（`.syx` ファイルから読み込み，書き出すとバイト単位で元どおりになります）．ネイティブ形式の状態（[docs/STATE-FORMAT.md](docs/STATE-FORMAT.md)）と，そのための JSON のサブセット，SHA-256，設定，パラメーターの安定した ID．Scala 形式のチューニング．パーサーはすべて，CI で libFuzzer を使ってファジングしています．
- **M3**：`keptone-engine`．ピッチと位相，レベル，オペレーターとピッチのエンベロープ，LFO，コントローラー，ポルタメント，フィードバックの各法則と，ボイスを実装しました．ノートをボイスに振り分けるパートは，ポリとモノに対応し，演奏中にパッチを変更することもできます．テストでは，各法則を厳密な値と比べています．ボイスの制御値も，4 つのサンプルレートそれぞれで厳密な値と照合しています．これらのテストは，CI の各システムで実行しています．
- **M4**：ボイスをサンプルとして計算する方式でのアンチエイリアシング．内部のレートをホストの整数倍に上げ，信号が跳ぶ点や折れる点を帯域制限し，自分自身を変調するオペレーターの倍音をナイキスト周波数で打ち切っていました．M5c では，そのすべてを積分に置き換えました．
- **M5a**：`keptone-host` と `keptone-clap`．演奏できる CLAP プラグインと，その中身にあたる，プラグイン形式に依存しないプロセッサーです．識別子の付いたノート，ノートエクスプレッション，MIDI 1.0 と MIDI 2.0，MPE，音色のシステムエクスクルーシブメッセージを受け付けます．パラメーターは，オートメーションでもモジュレーションでも動かすことができ，モジュレーションはパート全体にもノートごとにもかけられます．状態には音色のメモリも含まれ，プログラムチェンジで音色を選べます．オーディオスレッドで動く部分は，メモリを確保せず，待つこともありません．CI では，プッシュのたびに，この性質を LLVM の RealtimeSanitizer で確かめ，三つのシステムで clap-validator にプラグインを検証させています．
- **M5b**：DX7 の同系機．DX1，DX5，TX7，DX7II，DX7s，TX802 のパフォーマンスとシステム設定を，Keptone のパートと Keptone 自身の設定として読み込みます．音色のメモリと並んでパフォーマンスのメモリがあり，プログラムチェンジでどちらからでも選べます．1 つのパラメーターを変更するメッセージは，そのパラメーターだけを変えます．何も変えていないデータは，書き出すとバイト単位で元どおりになります（DESIGN §11.7）．
- **M5c**：連続時間の信号を積分して，出力のサンプルを計算する方式．ボイスを，どの法則も形を変えない区間に分け，それぞれの区間を，誤差の上限が許すかぎり長いパネルに分けます．すべてのボイスがパネルの上で出した値を，1 つのフィルターでホストのサンプルに変えます（MATH §11）．変調がどれほど深くても，サンプルレートがいくつであっても，帯域の中に折り返す成分はありません．演奏者やホスト，メッセージが変えた値は直線に沿って動き，どの法則もその直線をたどります．コントローラーやベンドだけでなく，鳴っているノートのパッチの数値もすべて同じです（MATH §0.8）．ボイスを動かすものをすべて動かした 153 の場面（44.1 kHz から 768 kHz）で，出力は厳密な値から 1.3·10⁻¹³ 以内に収まっています．適合性テスト用パッチのノートをレンダリングすると，2 倍のレートでのレンダリングとの差は −276 dB 以下です．
- **M6a**：`keptone-vst3`．CLAP プラグインと同じように Rust で書いた VST3 プラグインです．インターフェースは手で宣言し，テストで Steinberg のヘッダーと照合しています．ホストのオートメーションは，どのようなブロックに区切られていても，ホストが描いた直線のとおりにサンプルごとに動きます．MIDI のコントローラーの値は，binary64 のままパートに届きます．音色とパフォーマンスのメモリは，ホストからはプログラムの一覧として見えます（DESIGN §7.2）．CI では，三つのシステムで，最も厳しい設定の pluginval と，そこに含まれる Steinberg のバリデーターにプラグインを検証させています．
- **M6b**：`keptone-auv2`．macOS 用の Audio Unit です．ホストは，どのスレッドからでも呼び出すことができ，そのためにレンダリングが待たされることはありません．ホストが指定したランプを直線のまま鳴らし，MIDI 2.0 のパケットや，キーとキーの間の高さのノートも受け付けます．CI では，macOS の `auval` と pluginval に検証させています．

次は **M7** です．とくに変調の深い音色で，ボイスの計算を軽くします．また，プロセッサーの命令セットの世代ごとにコードを用意し，1 つのプロセッサーで何ボイスまで鳴らせるかを表にまとめます（DESIGN §16）．スタンドアロン版は，その後で作ります．

| クレート | 実装する内容 | マイルストーン |
| --- | --- | --- |
| `mutos-math` | [MUTOS](https://github.com/yumakakei/mutos) の初等関数のクレートをそのまま取り込んだもの（turn 単位で表した位相の正弦，指数関数，対数関数．誤差はどれも 0.51 ulp 以内） | M5 |
| `keptone-math` | binary64 の数値計算法（sinc，ケプラー方程式のソルバー，剰余の上限を伴うべき級数，パネルの求積則，出力のカーネル） | M1，M3，M5 |
| `keptone-model` | 型付きのパッチモデル，オペレーターのグラフと DX7 のアルゴリズム，パーサー（DX7 の SysEx・`.syx` ファイル，ネイティブ形式の状態，Scala 形式のチューニング） | M2，M3 |
| `keptone-engine` | ボイス，エンベロープ，LFO，オペレーターのグラフ，フィードバック，出力 | M3，M5 |
| `keptone-tools` | コマンドラインツール（オフラインレンダリング，2 つのレートのレンダリングの差とジッパーノイズの測定，`.syx` の操作，ベンチマーク） | M3 以降 |
| `keptone-rt` | オーディオスレッドとほかのスレッドをつなぐキュー | M5，M6b |
| `keptone-host` | プラグイン形式に依存しないプロセッサー（パラメーター，イベント，スレッド，状態） | M5 |
| `keptone-clap` | CLAP プラグイン（ABI は手で宣言） | M5 |
| `keptone-vst3` | VST3 プラグイン（ABI は手で宣言） | M6a |
| `keptone-auv2` | Audio Unit（ABI は手で宣言） | M6b |
| `keptone-cpu` | プロセッサーの機能と，使用するカーネルのレベル | M7 |
| `keptone-kernels` | 内側のループをベクトル化したアセンブリ（アーキテクチャと命令セットのレベルごとに用意） | M7 |
| `keptone-sys` | OS の関数（手で宣言） | 必要に応じて |
| `keptone-platform` | Win32，AppKit，X11，Wayland 上のエディターのウィンドウ | M8a |
| `keptone-render` | エディターのシーンとそのレンダラー（基準となる CPU 版，Direct3D 12，Metal，Vulkan） | M8a |
| `keptone-ui` | エディター | M8a〜M8e |

## 仕様

- [docs/MATH.md](docs/MATH.md)：モデルと数値計算法は，この文書だけに記述しています．コードはこれに従い，挙動を変えるときは，まずこの文書を変更します．
- [docs/DESIGN.md](docs/DESIGN.md)：アーキテクチャ，クレート，スレッド，データ形式，方針，マイルストーン，未決事項．
- [docs/UI.md](docs/UI.md)：エディター．[docs/mockups/](docs/mockups/README.md) にモックアップが，[assets/themes/](assets/themes/) に 3 つの組み込みテーマがあります．
- [docs/REFERENCES.md](docs/REFERENCES.md)：出典．文書とコードは，[LEVIEN-EG] のようなキーで引用します．
- [docs/VERIFICATION.md](docs/VERIFICATION.md)：暫定的に採用した値の一覧です．それぞれ，その値を使うマイルストーンを完了する前に，独立した出典と照合します．
- [docs/LOAD.md](docs/LOAD.md)：プロセッサーのコアを発音にどれだけ使うかを，アルゴリズムと変調の深さごとに示した表です．
- [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md)：Keptone が依存するもの，その理由，ライセンス，バージョン．

## ビルドとテスト

最新の stable の Rust と，Clang および LLD を使います．どのシステムでも，リンクは Clang をドライバーとして LLD で行います（`.cargo/config.toml`）．Linux と Windows では，エディターのシェーダーを，ビルドの中で `dxc`（DirectX Shader Compiler）がコンパイルします．PATH にあるもののほか，`KEPTONE_DXC` で指定したものを使うこともできます．CI では LLVM 23 と `dxc` を使い，そのリリースを `ci/setup.sh` で固定しています．x86-64 向けのビルドは x86-64-v3（AVX2，FMA，BMI2）を対象とし，AVX-512 向けにコンパイルするコードは，すべて 512 ビット幅のベクトルを使います．macOS 向けのビルドは，Apple シリコンと macOS 27 以降を対象としています．

```bash
cargo build --release --locked
```

```bash
bash ci/clap.sh
bash ci/vst3.sh
```

```bash
bash ci/rust.sh
```

`bash ci/plugins.sh` は，プラグインをビルドし，そのシステムのホストが読み込む形にして `target/plugins/` に置きます．CLAP プラグインの `Keptone.clap` は，Linux では `~/.clap/`，macOS では `~/Library/Audio/Plug-Ins/CLAP/`，Windows では `%LOCALAPPDATA%\Programs\Common\CLAP\` にコピーして使います．VST3 プラグインの `Keptone.vst3` は，どのシステムでもディレクトリです．Linux では `~/.vst3/`，macOS では `~/Library/Audio/Plug-Ins/VST3/`，Windows では `%LOCALAPPDATA%\Programs\Common\VST3\` にコピーします．Audio Unit の `Keptone.component` は macOS だけのもので，`~/Library/Audio/Plug-Ins/Components/` にコピーします．[clap-validator](https://github.com/free-audio/clap-validator) と [pluginval](https://github.com/Tracktion/pluginval) がある場合は，`bash ci/plugins.sh <clap-validator> <pluginval>` でプラグインの検証も行えます．macOS では，Audio Unit を上の `Components/` にコピーしたうえで，システムの `auval` でも検証します．CI でも push のたびに 3 つのシステムでビルドと検証を行っており，できたプラグインは実行結果とともに 2 週間保存しています．

`ci/clap.sh` と `ci/vst3.sh` は，`keptone-clap` と `keptone-vst3` のテストが宣言と照合する，CLAP と VST 3 の C API のヘッダーを取得します．どちらも，`thirdparty/` のサブモジュールが記録しているコミットから取得します．全体が必要な場合は，`git submodule update --init` を使います．`keptone-auv2` の宣言は，macOS でのテストで，システムの SDK のヘッダーと照合します．`bash ci/mutos-math.sh` は，`crates/mutos-math` が，取り込み元のコミットにある MUTOS のクレートと同じであることを確かめます．`ci/rust.sh` は，コードの整形，clippy（警告はすべてエラー扱い），ドキュメントを検査し，dev と release の両方のプロファイルでテストを実行します．`bash ci/targets.sh test` は，512 ビット幅のベクトルを使う x86-64-v4 向けにワークスペースをビルドし，プロセッサーが AVX-512 を備えていればテストも行います．`bash ci/emulated.sh <sde64>` は，[Intel SDE](https://www.intel.com/content/www/us/en/developer/articles/tool/software-development-emulator.html) で Haswell，Alder Lake，Arrow Lake，Skylake-SP，Ice Lake-SP，Sapphire Rapids をエミュレートしてテストを実行します．`bash ci/python.sh` は `scripts/` を ruff で検査し，`reuse lint` はすべてのファイルについて著作権とライセンスの表記を確認します．`bash ci/fuzz.sh setup` は，ファジングに必要な，バージョンを固定した cargo-fuzz と，AddressSanitizer を組み込んだ標準ライブラリをインストールします．`bash ci/fuzz.sh <秒数> <コーパス> <クラッシュ>` は，`keptone-model` の各パーサー，`keptone-host` の各デコーダー，そしてホストから呼び出される各プラグインの全体を x86-64 の Linux 上で，libFuzzer を使って指定した秒数だけファジングします．CI では，push のたびに 1 分ずつ，毎日 30 分ずつ，このファジングを行っています．`bash ci/sanitizers.sh` は，ホストと同じようにプラグインを動かすテストを，LLVM のサニタイザーで検査しながら実行します．リアルタイム処理，アドレス，スレッドの 3 種類があり，対象のシステムはファジングと同じです．必要な標準ライブラリは，`bash ci/sanitizers.sh setup` でインストールします．

## ライセンス

Keptone は GNU Affero General Public License バージョン 3 またはそれ以降のバージョン（`LICENSES/AGPL-3.0-or-later.txt`）のもとで配布する自由ソフトウェアです．各ファイルには [REUSE](https://reuse.software/) 仕様の形式で著作権者とライセンスを記しており，`reuse lint` でその表記を検査しています．

リポジトリには Yamaha のファームウェア，ROM のテーブル，ファクトリーボイスを含めていません（docs/DESIGN.md §14）．Yamaha および DX7 はヤマハ株式会社の商標または登録商標であり，ここでは Keptone が演奏するパッチの種類を示すためにのみ用いています．Keptone はヤマハ株式会社とは関係がありません．VST は Steinberg Media Technologies GmbH の登録商標です．
