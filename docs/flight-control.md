# 飛行制御とパイロットの運動

本書は二系統尾翼の指令、FBW、actuator、パイロットの移動質量、身体目標、入力機器の境界を定義する。
座標系・積分・空力・接触は[飛行力学](flight-dynamics.md)、保存・queryは[データ形式](data-and-formats.md)、UIと利用者向け操作は[ゲームとUI](gameplay-and-ui.md)に従う。

## 状態の所有と二系統入力

- 制御、authority混合、actuator、身体の位置・速度・保持目標は共有Rust coreの決定的な状態とする。
- WebとNativeの入力adapterは機器の値を機器非依存のintentへ変換し、整数tickへ割り当てる。
- controllerは直前成功tickのbody角速度、姿勢、対気速度と採用済みのPID memoryを観測する。
- adapterに追加の制御ループや物理定数を置かない。
- DOM、Gamepad API、OSイベント、描画はこのcore境界に含めない。

| 型 | 意味と範囲 |
|---|---|
| `TailPilotIntent` | normalized nose-up/right-turn。各閉区間[-1,1] |
| `TailRateTarget` | body正方向のpitch q / yaw r目標。入力ownerが選択controllerの軸別使用範囲へ写像する |
| `TailIncidence` | 水平・垂直尾翼のphysical effective incidence。principal angleの閉区間±π rad。機械stopは機体JSONで指定 |
| `PilotPositionDemand` | 入力ownerが作る身体位置需要。`TailPilotPositionCommand`の`Set`要求または`Hold`を包む境界型 |
| `TailPilotPositionCommand` | 身体位置の`Set`要求または`Hold`。`PilotPositionDemand`の中身 |
| `ControlMode` | Manual、Assist、Shared（authority）、Automaticの直和型 |
| `TailFlightTickState` | body/pilot state、二系統incidence、保持pilot target、固定長PID memory、整数tickの単一正本 |

- 独立したroll入力は持たない。
- manualの正nose-up/right-turnは、それぞれ水平・垂直尾翼の負incidence側へ写像する。正負別の使用角限界はcontroller JSONから取る。
- observed roll rateを操作量に使わない。

FBW authorityは舵指令だけに適用する。Manualはpilot指令、Automaticはcontroller指令を選び、Sharedは有限な $a\in[0,1]$ で線型混合する。

```math
u=(1-a)u_{pilot}+a u_{FBW}
```

Assistは混合を行わない。手動操舵感度を維持し、昇降舵へ角速度減衰 $K_q=0.2\ \mathrm{s}$ を加算する。方向舵は手動指令だけとする。

```math
\delta_e=\mathrm{clamp}(\delta_{e,pilot}+K_q q),\qquad \delta_r=\delta_{r,pilot}
```

clampは既存のcontroller使用角範囲へ適用する。記録のfeedback成分は減衰項 $K_q q$ だけとし、PID cascadeの積分はManualと同じく凍結する。迎角guardは組込み経路で従来どおり適用する。

- Informationは表示だけへ作用する。
- 現行の選択は手動・アシスト・混合・自動の4種である。手動・混合・自動のauthorityは0・controller JSONのA・1へ解決し、アシストはauthorityを持たない。同梱Aは0.5で、既定の選択は混合とする。
- 旧LightとExpertの現行選択は同じ混合へ正規化する。archiveの記録時の分類と値は元のmetadataを保持する。
- 封印した実効`ControlMode`をUI・記録・PBへ使い、保存後に現在のAssistanceやcontrollerから再解決しない。
- 身体の位置目標は舵authorityと独立であり、Automaticでも入力できる。
- 未入力時は保持中の目標を使用する。

## controller JSONとPID

- 所有: controller JSONはID、合法テンプレート、各PID、入力目標範囲、尾翼の使用角範囲、body rate範囲、混合比、迎角保護を定義する。機械stopと軸別physical slewは機体JSONが所有する。
- pitch: Rate、AttitudeRate、AirspeedAttitudeRate、AnalyzerAutopilotを選ぶ。yawはRate、HeadingRate、AnalyzerHeadingHoldを選び、省略した外側の段の目標は入力から供給する。
- 各PID: Kp・Ki・Kd、積分寄与の上下限、出力上下限、微分フィルタ時定数を持つ。Iと出力の区間は0を含み、[0,0]で無効化できる。
- 符号: 速度誤差は観測速度−目標速度、姿勢・heading・rateの誤差は目標−観測とする。正のq/r要求を負の尾翼incidenceへ変換する。
- 運動学: Euler角速度とbody q/rを正規321変換で接続する。heading誤差と観測差分は同じ最短角差を使う。正規姿勢分解の特異点では外側観測を未取得とし、body rateの減衰制御を使う。
- 同梱設定: 既定は二軸Rate-P、Kp 0.2 s、Ki/Kd 0、使用角とrate範囲±0.2、A 0.5とする。同じ実効Aで従来のRate-P式と一致する。Setupでは既定（rate）とAnalyzer系統のオートパイロット19種（slew010、exp06-g0110、guardkq-cruise87、cruise87-slew009-flare05、dob、turb212、quiet1、turb231、quiet-relerr14、ev015、quiet-ev015、cg-var4、distance-win20lag01、quiet-ev015-exact、cg-ticks8、cg-gatet2、quiet-win16、spanwise-vf91、balanced-c96）を同梱制御器として選択できる。guardkq-cruise87とcruise87-slew009-flare05は重心が正しい前提の距離・静穏指向、dobは未知の重心ずれを外乱推定で吸収する指向、turb212とquiet1は厳しい環境向けの頑健指向であり、turb231はturb212系の保護に下降流・ガストへの速い速度調整（MacCready推定時定数0.8 s）を加えた頑健指向であり、quiet-relerr14は静穏代表（relerr14-ev02）の真値適応形で、転移可能なcap付き迎角ガード（floor cap 0.03 rad）を持ち、センサー誤差対策である逆接続検知とガードcap解除は持ち込まず、方位gainは真値用に1.0へ再調整する（stage52C掃引: 正式型でrud10 40/70、rud06 27/70、rud03 22/70、none同一。静穏型でのrud10は未検証。stage53真値全天候（calm/mild/typical/challenging/near-limit）でquiet-relerr14は525.6/516.6/396.5/482.0/465.8 m、hands-off比1.32–1.35倍、昇降舵移動4.83/4.79/3.62/4.58/4.38°であり、turb231比はtypicalで−0.6 m、他天候で+1.9–+4.0 m、舵移動は全天候で少ない）。ev015は正式均衡型（phase2-ev015win27-holdjump）の案2 protection template形で、turb231真値文書へev015逆接続検知の有効化と方位gain 1.0を加える。quiet-ev015は静穏代表q-ev015の案2形で、quiet-relerr14真値文書の逆接続検知を証拠フロア0.15 sで有効化する。cg-var4はCG代表の尾翼要素（sched90ダンパとev02win27var4検知ゲート）の真値適応形で、尾翼ダンパ（姿勢gain 0.08、角速度gain 0.2 s、指令slew 0.0349 rad/s）と需要分散フロア4e-4 rad²の逆接続検知だけを持ち、速度・フレア・方位保持・重心移動は自動化しない。stage54真値全天候（seed 42、パイロットtrim保持）でev015は523.7/514.5/397.2/478.5/461.7 m、quiet-ev015は525.6/516.6/396.5/482.0/465.8 mであり、いずれも検知無効形と完全一致し、方位gain 0.6/1.0/1.5で距離は同一（typical横ずれ−1.6/−0.3/+0.1 m）であるため方位gain 1.0に真値での代償はない。cg-var4は423.0/415.7/322.2/386.9/372.6 mでhands-off比+23〜+31 m、昇降舵移動0.38–0.43°であり、検知有効・無効で完全一致する。distance-win20lag01は距離代表d-win20lag01（cruise 8.75 m/s、沈下gain 0.23、ev02・窓2.0 s・需要分散フロア4e-4 rad²の逆接続検知、方位gain 1.0）の案2形で、q_dot lag 0.1 sと方位推定はセンサー誤差対策のため持ち込まない。quiet-ev015-exactは静穏代表q-ev015の検知ゲートを測定値どおり（証拠フロア0.15 s、窓1.5 s、位相モード0、需要分散フロア4e-4 rad²）に持つ案2形であり、stage54のquiet-ev015（窓2.7 s、位相モード2、分散フロアなし）は保存する。cg-ticks8はCG頑健候補amp05trap ticks8の尾翼ダンパと窓1.8 s・需要分散フロア4e-4 rad²の逆接続検知だけを持つ案2形で、探査注入と重心スケジュールは持ち込まず、cg-var4は保存する。cg-gatet2はCG頑健候補gateT2の尾翼ダンパと証拠フロア0.15 s・窓2.0 s・需要分散フロア4e-4 rad²の逆接続検知だけを持つ案2形で、q_dot lag・探査注入・重心スケジュールは持ち込まず、cg-ticks8とcg-var4は保存する。CG代表win27lag01はcg-var4との差分がq_dot lagだけであり真値文書が同一となるため、新規同梱せずcg-var4の説明へ同一性を記録する。quiet-win16は静穏代表候補q-win16（stage59 C、relerr14静穏則に証拠フロア0.15 s・窓1.6 s・位相モード0・需要分散フロア4e-4 rad²の逆接続検知）の案2形で、early threshold 1.7とq_dot lag 0.1 sはセンサー誤差対策のため持ち込まず、quiet-ev015-exactとquiet-ev015は保存する。CG代表候補lag02（stage59 B、win27lag01ゲートのq_dot lag 0.2 s）はcg-var4との差分がq_dot lagだけであり真値文書がcontroller ID以外同一となるため、新規同梱せずcg-var4の説明へ同一性を記録する。spanwise-vf91はspanwise深部後継vf91+kbank025（stage61 E、巡航10.0 m/s、速度下限9.1 m/s、方位gain 2.75、bank gain −0.25、方向舵時定数0.1 s、外乱推定上限0.17）の転移可能要素をev015文書へ写した案2形で、bank項・方向舵deadband・adapt・方位推定・探査はtemplate項目がなく持ち込まない。stage56真値測定（seed 42、パイロットtrim保持、案1=検知無効・案2=検知有効の両案）ではdistance-win20lag01は529.5/520.5/399.2/486.2/469.9 m、昇降舵移動4.95/4.94/3.69/4.67/4.46°であり、guardkq-cruise87（528.7/519.6/399.0/484.9/468.6 m）比+0.2〜+1.3 mで悪化天候はなく、案1とcalm・typical・near-limitで完全一致し、方位gainはtypicalで0.6が399.14 m・横ずれ−1.1 m、1.0が399.17 m・−0.2 m、1.5が399.17 m・0.0 mであるため1.0を維持する。quiet-ev015-exactは525.6/516.6/396.5/482.0/465.8 m、cg-ticks8は423.0/415.7/322.2/386.9/372.6 mであり、stage57検証でいずれも既存quiet-ev015・cg-var4と全天候で完全一致し、新規3種とも案1（検知無効）と全天候およびcalm・near-limitのseed 777・2026で完全一致することを確認した。cg-ticks8へ単調な重心移動（trimから後方25%へ5–45 sで移動し保持）を併用した516.0/507.3/307.1/470.8/451.9 mもcg-var4と完全一致する。既存13種は保存する。stage58真値測定（seed 42、パイロットtrim保持、案1=検知無効・案2=検知有効の両案を全天候）ではcg-gatet2とwin27lag01はいずれも423.0/415.7/322.2/386.9/372.6 m、昇降舵移動0.43/0.42/0.38/0.41/0.40°であり、案1・案2・既存cg-ticks8・cg-var4と全天候で完全一致し、calm・near-limitのseed 777・2026でも案1・案2が完全一致する。単調な重心移動の併用でも516.0/507.3/307.1/470.8/451.9 mで完全一致し、悪化天候はないため、案2形のcg-gatet2を新規同梱し、案1単独の同梱とwin27lag01の重複同梱は棄却する。既存16種は保存する。stage59検証では同梱17種（既定とオートパイロット16種）の文書・manifest SHA-256（全37件）・生成契約（17種、7a8921d1）・説明の尾翼のみ／重心パイロット操作を確認し、cg-gatet2は全天候423.0/415.7/322.2/386.9/372.6 mで案1・cg-ticks8と完全一致し、単調重心移動併用でも516.0/507.3/307.1/470.8/451.9 mで完全一致した。FDI有効7種のうちcg-var4・cg-ticks8・cg-gatet2の表示名とcg-var4・cg-ticks8・quiet-ev015-exactの説明へ逆接続検知を明記し、保護選択の証拠フロア・需要分散フロアの記載を全案2形へ揃えた。制御器文書と挙動は変更しない。stage60検証では同梱17種×全天候（seed 42、パイロットtrim保持）を再飛行し、manifest SHA-256（全38件、制御器18文書）と生成契約（18種、376687ae、quiet-win16を含むTS union）を再生成・確認し、FDI有効7種の検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で完全一致し、cg-gatet2は423.0/415.7/322.2/386.9/372.6 mでcg-ticks8・cg-var4と完全一致し、単調重心移動併用でも516.0/507.3/307.1/470.8/451.9 mで完全一致した。quiet-win16案2形は525.6/516.6/396.5/482.0/465.8 m、昇降舵移動4.83/4.79/3.62/4.58/4.38°でquiet-ev015-exactと全天候・seed掃引・単調重心移動併用で完全一致し悪化天候はないため案2形を新規同梱し、案1単独の同梱は棄却する。lag02案2形はcg-var4と全天候・seed掃引・単調重心移動併用で完全一致するため重複同梱を棄却する。既存17種は保存する。stage61検証では同梱18種（既定とオートパイロット17種）×全天候（seed 42、パイロットtrim保持）を再飛行し、全オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、quiet-win16は525.6/516.6/396.5/482.0/465.8 m・昇降舵移動4.83/4.79/3.62/4.58/4.38°でquiet-ev015-exactと一致し、cg-var4・cg-ticks8・cg-gatet2は423.0/415.7/322.2/386.9/372.6 mで一致し、悪化天候はない。FDI有効8種（ev015、quiet-ev015、cg-var4、distance-win20lag01、quiet-ev015-exact、cg-ticks8、cg-gatet2、quiet-win16）は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で完全一致し、quiet-win16とquiet-ev015-exact、cg-gatet2とcg-ticks8・cg-var4もseed掃引と単調重心移動併用（quiet系529.0/520.5/402.4/488.0/471.9 m、cg系516.0/507.3/307.1/470.8/451.9 m）で完全一致した。manifest SHA-256（全38件、制御器18文書、未掲載なし）と生成契約（18種、376687ae、quiet-win16を含むTS union）を確認し、全18種の説明が尾翼のみ操作・重心パイロット操作を明記することを確認した。manifestの旧9件（slew010、exp06-g0110、guardkq-cruise87、cruise87-slew009-flare05、dob、turb212、quiet1、turb231、既定rate）のprocessingへ尾翼のみ・重心パイロット操作の結尾を補い全18件へ揃えた。制御器文書と挙動は変更しない。stage62検証では同梱18種のうち既定rate（391.1/384.6/298.8/358.5/345.4 m）・cg-var4（423.0/415.7/322.2/386.9/372.6 m）・quiet-ev015-exact（525.6/516.6/396.5/482.0/465.8 m）等を再飛行してstage61数値と一致し、manifest SHA-256（全38件、制御器18文書）と生成契約（18種、376687ae）を確認した。CG代表候補lag026（stage61 B、q_dot lag 0.26 s）はcg-var4との差分がq_dot lagだけであり、案2形はcontroller ID以外byte同一、全天候・seed掃引・単調重心移動併用（516.0/507.3/307.1/470.8/451.9 m）・FDI有効無効で完全一致するため重複同梱を棄却しcg-var4の説明へ同一性を記録する。深部特化persistGate（stage61 B、alpha6theta03lim5persistGatetau10thr002）はdamper-assistのpersist gateにtemplate項目がなく、assistを落とした形はcg-var4とcontroller ID以外byte同一で全天候・seed掃引・単調重心移動併用で完全一致し、templateで表せる常時on近似（pitch gain 0.38、迎角ガード有効）は472.8/463.9/352.5/429.2/412.3 m・昇降舵移動1.44/1.41/1.16/1.34/1.30°（cg-var4比3.1–3.4倍）、単調重心移動併用522.6/512.9/332.2/475.9/457.6 m（舵移動2.7倍）、FDI有効無効一致であるが、測定されたpersist gate形ではなく常時on assistはanalyzerで棄却済み（stage60、境界−9、LF airspeed 1.14倍）のため同梱を棄却する。spanwise vf91+kbank025は全要素を落とした形がev015とcontroller ID以外byte同一で全天候・seed掃引・単調重心移動併用で完全一致し、転移可能要素だけを写した案2形spanwise-vf91は537.9/527.5/402.0/487.5/468.4 m、昇降舵移動3.61/3.50/3.06/3.09/2.92°でev015比+14.2/+13.0/+4.9/+9.0/+6.7 m、悪化天候はなく舵移動と横ずれも減り、単調重心移動併用でも548.3/537.9/409.9/497.5/478.0 m（ev015比+22.7/+20.8/+7.0/+14.0/+10.3 m、舵移動約半分）、FDI有効無効も全天候・seed掃引で完全一致するため案2形を新規同梱し、案1単独と全要素落とし形の重複同梱は棄却する。既存18種は保存する。stage63検証では同梱19種（既定とオートパイロット18種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 m・昇降舵移動3.61/3.50/3.06/3.09/2.92°でev015比+14.2/+13.0/+4.9/+9.0/+6.7 m、turb231比も悪化天候はなく、calm・near-limitのseed 777・2026はseed 42と一致し、単調重心移動併用でも548.3/537.9/409.9/497.5/478.0 mでev015・turb231を上回った。FDI有効9種（ev015、quiet-ev015、cg-var4、distance-win20lag01、quiet-ev015-exact、cg-ticks8、cg-gatet2、quiet-win16、spanwise-vf91）は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で完全一致した。manifest SHA-256（全39件、制御器19文書、未掲載なし）と生成契約（19種、66a97243、spanwise-vf91を含むTS union）を確認し、全19種の説明が尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。stage64検証では同梱19種の文書がstage63完全再飛行（19種×5天候、全18 autopilotが既定rate超え、spanwise-vf91 537.9/527.5/402.0/487.5/468.4 m、FDI9種81/81一致）から不変であるため再飛行せず、manifest SHA-256（全39件、制御器19文書）と生成契約（19種、66a97243）と全19種説明の尾翼のみ・重心パイロット操作を確認した上で、新規候補の両案（案2形新規同梱／重複・転移不可棄却）をseed 42・5天候で判定した。CG imm2（stage63 B）はpersist gateにtemplate項目がなく、assist落とし形はcg-var4とcontroller ID以外byte同一、常時on近似（pitch gain 0.78、迎角ガード有効・floor gain 9）は494.4/484.8/362.7/447.5/429.5 m・昇降舵移動2.31/2.26/1.68/2.09/2.00°（cg-var4比4.5–5.4倍、横ずれも悪化）、単調重心移動併用530.4/521.3/344.4/484.2/465.4 m、FDI有効無効一致であるが測定されたpersist gate形ではなくanalyzerで棄却済みのため同梱を棄却する。spanwise vf90+kbank025転移形（速度下限9.0 m/sのみspanwise-vf91と差異）は全天候でspanwise-vf91と完全一致しFDI有効無効も一致するため重複同梱を棄却する。quiet win15875案2形（窓1.5875 sのみquiet-win16と差異）とCG lag026var35案2形（需要分散フロア3.5e-4 rad²のみcg-var4と差異）はいずれも全天候で既存文書と完全一致しFDI有効無効も一致するため、真値では無効なゲート差異として重複同梱を棄却する。stage63 Fのlag026移植（distance・quiet）はq_dot lagにtemplate項目がなく既存文書とcontroller ID以外byte同一のため棄却する。均衡候補c96k275rtau025（stage63 E、巡航9.6 m/s、方位gain 2.75、方向舵時定数0.25 s）の転移可能要素をev015文書へ写した案2形balanced-c96は541.1/530.2/401.9/488.6/468.6 m、昇降舵移動4.14/4.03/3.06/3.58/3.37°でev015比+17.3/+15.6/+4.7/+10.0/+6.9 m、悪化天候はなく舵移動と横ずれも減り、spanwise-vf91比は+3.1/+2.7/−0.1/+1.0/+0.2 m、単調重心移動併用でも549.1/538.4/409.4/497.0/477.0 m（ev015比+23.6/+21.3/+6.5/+13.5/+9.3 m、舵移動約6割）、FDI有効無効も全天候で完全一致するため案2形を新規同梱し、案1単独の同梱は棄却する。既存19種は保存する。stage65検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°でev015比+17.3/+15.6/+4.7/+10.0/+6.9 m、spanwise-vf91比+3.1/+2.7/−0.1/+1.0/+0.2 m、calm・near-limitのseed 777・2026でも同一、単調重心移動併用でも549.1/538.4/409.4/497.0/477.0 mで悪化天候はない。FDI有効10種（ev015、quiet-ev015、cg-var4、distance-win20lag01、quiet-ev015-exact、cg-ticks8、cg-gatet2、quiet-win16、spanwise-vf91、balanced-c96）は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef、balanced-c96を含むTS union）を確認し、全20種の説明とmanifest processingが尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可棄却）をseed 42・5天候で判定した。CG theta05slew005（stage64 B深部特化、persist gate付きdamper assist）はpersist gateにtemplate項目がなく、assist落とし形はcg-var4とcontroller ID以外byte同一、常時on近似（pitch gain 0.58、迎角ガード有効・floor gain 6）は486.0/476.7/359.3/440.6/423.0 m・昇降舵移動1.91/1.88/1.46/1.76/1.69°（cg-var4比3.9–4.5倍、横ずれも悪化）、単調重心移動併用527.9/519.0/340.0/482.7/464.2 m、FDI有効無効一致であるが測定されたpersist gate形ではなく常時on assistはanalyzerで棄却済みのため同梱を棄却する。spanwise c102vf90（stage64 E深部特化、巡航10.2 m/s・速度下限9.0 m/s）転移形は536.3/526.2/402.0/487.1/468.4 mでspanwise-vf91比−1.6/−1.4/0.0/−0.4/−0.1 m、balanced-c96比もtypical以外で悪化するため同梱を棄却する。交換c99vf92（巡航9.9 m/s・速度下限9.2 m/s）転移形は538.7/528.3/402.0/487.8/468.5 mでspanwise-vf91比+0.8/+0.8/0.0/+0.3/+0.1 mであるがbalanced-c96比−2.3/−1.9/+0.1/−0.8/−0.1 m、noise c97vf91（巡航9.7 m/s・速度下限9.1 m/s）転移形は540.5/529.7/402.0/488.5/468.7 mでbalanced-c96比−0.6/−0.5/+0.1/−0.1/+0.1 mであり、いずれもspanwise-vf91とbalanced-c96の中間巡航の同族形で独立した役割がなく、測定された交換・noise特化形でもないため重複同梱を棄却する。c98vf92は同族の中点である。quiet ticks14案2形はquiet-win16と、distance thr1325・ticks12案2形はdistance-win20lag01と、probe amp04875eth4125・lag021・amp04875trapeth41875の尾翼要素形はcg-ticks8と、いずれもcontroller ID以外byte同一（signature ticks・early threshold・探査振幅・q_dot lagにtemplate項目がない）ため重複同梱を棄却する。quiet var35案2形（需要分散フロア3.5e-4 rad²のみquiet-win16と差異）は全天候でquiet-win16と完全一致しFDI有効無効も一致するため、真値では無効なゲート差異として重複同梱を棄却する。既存20種は保存する。stage66検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage65数値と一致した。FDI有効10種（ev015、quiet-ev015、cg-var4、distance-win20lag01、quiet-ev015-exact、cg-ticks8、cg-gatet2、quiet-win16、spanwise-vf91、balanced-c96）は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef、balanced-c96を含むTS union）を確認し、全20種の説明とmanifest processingが尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可棄却）をseed 42・5天候で判定した。CG theta05slew005（stage65 B第三fresh確認、persist gate付きdamper assist）とB_cmdSlew30（stage65 B imm2kq04交換形、damper指令slew 30°/s）はpersist gateにtemplate項目がなく、assist落とし形はいずれもcg-var4とcontroller ID以外byte同一（thetaSlewConfも同様）、theta05slew005常時on近似（pitch gain 0.58、迎角ガード有効）は486.0/476.7/359.3/440.6/423.0 m・昇降舵移動1.91/1.88/1.46/1.76/1.69°でstage65価格と一致し、B_cmdSlew30常時on近似（pitch gain 0.78、迎角ガードfloor gain 9、指令slew 0.5236 rad/s）は494.4/484.8/362.7/447.5/429.5 m・昇降舵移動2.31/2.26/1.68/2.09/2.00°（cg-var4比4.5–5.4倍、横ずれも悪化）、単調重心移動併用530.4/521.3/344.4/484.2/465.4 m、FDI有効無効一致であるが、いずれも測定されたpersist gate形ではなく、B_cmdSlew30はanalyzerで舵移動・交換gateにより棄却済み、常時on assistもanalyzerで棄却済みのため同梱を棄却する。A_mode3・A_width008・B_kq03は同じimm2kq04 assist族でanalyzer棄却済みであり同じ判定である。spanwise c102vf91（stage65 E、巡航10.2 m/s・速度下限9.1 m/s）転移形は536.3/526.2/402.0/487.1/468.4 mでspanwise-vf91比−1.6/−1.4/0.0/−0.4/−0.1 m、balanced-c96比もtypical以外で悪化するため同梱を棄却する。交換c98vf90（巡航9.8 m/s・速度下限9.0 m/s）転移形は539.6/529.0/402.0/488.1/468.6 mでspanwise-vf91比+1.6/+1.4/0.0/+0.6/+0.1 mであるがbalanced-c96比−1.5/−1.2/+0.1/−0.5/−0.0 m、noise c97vf92rtau015（巡航9.7 m/s・速度下限9.2 m/s・方向舵時定数0.15 s）転移形は540.5/529.7/402.0/488.5/468.7 mでbalanced-c96比−0.6/−0.5/+0.1/−0.1/+0.1 mであり、いずれもspanwise-vf91とbalanced-c96の中間巡航の同族形で独立した役割がなく、kbank・deadband・adapt・推定器を落とした形は測定された交換・noise特化形でもないため重複同梱を棄却する。balrtau02（balanced巡航9.6 m/s・方向舵時定数0.20 s）転移形はbalanced-c96と全天候で距離・昇降舵移動が完全一致しFDI有効無効も一致するため、真値では無効な時定数差異として重複同梱を棄却する。est015形は推定器にtemplate項目がなく巡航・速度下限の部分集合へ帰着し上記判定に含まれる。quiet win159375（窓1.59375 s）・quiet win16var35（需要分散フロア3.5e-4 rad²）案2形はquiet-win16と、distance win19875（窓1.9875 s）案2形はdistance-win20lag01と、いずれも全天候で完全一致しFDI有効無効も一致するため、真値では無効なゲート差異として重複同梱を棄却する。stage65 Fのwin175ゲート・amp04875trapeth41875探査・kbank0125est015移植の尾翼要素形はcg-ticks8とcontroller ID以外byte同一（探査・kbank・推定器にtemplate項目がない）ため重複同梱を棄却する。既存20種は保存する。stage67検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage66数値と一致した。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef）を確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可・悪化棄却）をseed 42・5天候で判定した。CG lag026・assistSlew052・gateAssist003・imm mode3・imm kq03はpersist gate・assist slew等にtemplate項目がなく、assist落とし形はいずれもcg-var4とcontroller ID以外byte同一である。常時on近似のslew45・slew60・immCmdSlew15はいずれも494.4/484.8/362.7/447.5/429.5 m・昇降舵移動2.31/2.26/1.68/2.09/2.00°（cg-var4比4.5–5.4倍、typical横ずれ+16.8 m対+3.5 m）、単調重心移動併用530.4/521.3/344.4/484.2/465.4 m、slew30theta近似は486.0/476.7/359.3/440.6/423.0 m・昇降舵移動1.92/1.88/1.46/1.76/1.69°であり、FDI有効無効は一致するが、いずれも測定されたpersist gate形ではなくanalyzerで棄却済みのため同梱を棄却する。theta05slew005とpersistGateはstage66の価格と棄却判定を維持する。spanwise adaptau075（stage66 E深部後継、adapt時定数0.75 s）はadaptにtemplate項目がなく、転移可能部分集合のvf90形はadaptlim009・adaptlim012kpsi015・adaptkpsi015の部分集合とcontroller ID以外byte同一で537.9/527.5/402.0/487.5/468.4 m、spanwise-vf91と全天候で完全一致し、rtau0075転移形も完全一致するため重複同梱を棄却する。c101k250・c101k300転移形は537.1/526.8/402.0/487.3/468.4 mでspanwise-vf91比−0.9/−0.7/0.0/−0.2/−0.1 m、c1005転移形は537.5/527.2/402.0/487.4/468.4 mで−0.4/−0.4/0.0/−0.1/−0.0 mと悪化天候があるため同梱を棄却する。balanced c97vf93rtau02・c97vf92rtau02転移形は540.1/529.4/401.9/488.2/468.5 mでbalanced-c96比−1.0/−0.8/0.0/−0.4/−0.2 mと悪化するため棄却し、c96vf93rtau015・kbank075rtau025転移形は541.1/530.2/401.9/488.6/468.6 mでbalanced-c96と実質一致する（calmのみ+0.0005 m、他天候は距離一致）ため、kbank等の転移不可要素を落とした重複として棄却する。quiet win15875・win15875var35案2形はquiet-win16と、distance win15875・var35案2形はdistance-win20lag01と、いずれも全天候で完全一致しFDI有効無効も一致するため、真値では無効なゲート差異として重複同梱を棄却する。quiet ticks14、probe amp04875eth415625・kbank025only・kbank00625onlyの尾翼要素形は既存文書とcontroller ID以外byte同一（signature ticks・探査・kbankにtemplate項目がない）ため重複同梱を棄却する。既存20種は保存する。stage68検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage67数値と一致した。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、未掲載なし）と生成契約（20種、4b4accef）を確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可・悪化棄却）をseed 42・5天候で判定した。CG lag0245（stage67 B）はq_dot lagにtemplate項目がなく落とし形がcg-var4とcontroller ID以外byte同一であり、lag026ev0175win25案2形（証拠フロア0.175 s・窓2.5 s）は423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候・FDI有効無効で完全一致するため、真値では無効なゲート差異として重複同梱を棄却する。CG theta05slew01・theta04slew01・theta05kq03・gateassist008・slew30theta09（stage67 B）はpersist gate・assist slew等にtemplate項目がなく、assist落とし形はいずれもcg-var4とcontroller ID以外byte同一である。常時on近似はtheta05slew01が486.0/476.7/359.3/440.6/423.0 m・昇降舵移動1.91/1.88/1.46/1.76/1.69°（cg-var4比3.9–4.5倍、typical横ずれ+13.9 m対+3.5 m）、theta04slew01が480.3/471.2/356.6/435.6/418.4 m・昇降舵移動1.69/1.66/1.32/1.56/1.51°、theta05kq03が486.0/476.7/359.3/440.5/423.0 m・昇降舵移動2.01/1.97/1.49/1.83/1.75°、gateassist008が494.4/484.8/362.7/447.5/429.5 m・昇降舵移動2.31/2.26/1.68/2.09/2.00°、slew30theta09が500.1/490.3/364.5/452.3/434.0 m・昇降舵移動2.63/2.57/1.86/2.37/2.25°、単調重心移動併用でも529.9/520.9/347.3/484.1/465.3 m・昇降舵移動4.22/4.10/2.29/3.61/3.37°（typical横ずれ+25.5 m）であり、FDI有効無効は一致するが、いずれも測定されたpersist gate形ではなく距離の伸びに対して舵移動と横ずれが大きく悪化し、常時on assistはanalyzerで棄却済みのため同梱を棄却する。gate・probe候補（stage67 C）のdistance lag0115ticks11thr12875・probe amp048125trap00975eth41875・amp04875trap00975ticks11eth41875の尾翼要素形は既存文書とcontroller ID以外byte同一（q_dot lag・signature ticks・early threshold・探査にtemplate項目がない）であり、quiet win159375var35・distance win19875・distance win199375案2形はいずれも既存文書と全天候・FDI有効無効で完全一致するため、真値では無効なゲート差異として重複同梱を棄却する。spanwise adaptau用量（0.375/0.50/1.00/1.125 s）・adaptlim0075・adaptkpsi0075（stage67 E）はadaptにtemplate項目がなく、転移可能部分集合はいずれも速度下限9.0 m/sのvf90形とcontroller ID以外byte同一で537.9/527.5/402.0/487.5/468.4 m、spanwise-vf91と全天候で完全一致し、rtau0075-on-adapt・rudlim009・rudlim0105・kpsi350・kbank100転移形も全天候・FDI有効無効で完全一致するため重複同梱を棄却する。balanced atau075落とし形はbalanced-c96とcontroller ID以外byte同一である。stage67 Fのcg・distance・quiet win159375案2形はいずれも既存文書と全天候・FDI有効無効で完全一致し、quiet thetawin16・persistwin16、distance・quiet pkgadaptau075、cg・distance・quiet adaptend075、distance kbank0125、quiet kbank0375の尾翼要素形は既存文書とcontroller ID以外byte同一（persist gate・adapt・kbankにtemplate項目がない）ため重複同梱を棄却する。既存20種は保存する。stage69検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage68数値と一致した。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef）を確認し、全20種の説明とmanifest processingが尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可・悪化棄却）をseed 42・5天候で判定した。spanwise深部後継候補A4 atau0875+kpsi3125（stage68 E）はadapt時定数にtemplate項目がなく、転移可能部分集合（速度下限9.0 m/s・方位gain 3.125）は537.9/527.5/402.0/487.5/468.4 m・昇降舵移動3.61/3.50/3.06/3.09/2.92°でspanwise-vf91と全天候・FDI有効無効で完全一致し、単調重心移動併用でも548.3/537.9/409.9/497.5/478.0 mで一致するため重複同梱を棄却する。A3 atau075+kpsi3125・B3 kpsi3125+kbank0375・B4 kpsi3125+atau100の部分集合はA4とcontroller ID以外byte同一であり、A1 atau0625・A2 atau0875・adaptau075親のvf90部分集合、B1 kpsi325、B2 kpsi3125+rtau0125転移形も全天候でspanwise-vf91と完全一致するため重複同梱を棄却する。CG lag026周辺（stage68 B）のlag量形はq_dot lagにtemplate項目がなく落とし形がcg-var4とcontroller ID以外byte同一であり、lag026ev01625win25・lag026ev0175win25var35・lag026ev0175win26案2形はいずれも423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候・FDI有効無効で完全一致するため、真値では無効なゲート差異として重複同梱を棄却する。persistGate・theta05slew005（stage68 AでpersistGate維持・theta保存）はpersist gateにtemplate項目がなくassist落とし形がcg-var4とcontroller ID以外byte同一であり、persist周辺のtau15・thr003・slew005も同様である。常時on近似はpersistTheta035が476.8/467.8/354.8/432.7/415.6 m・昇降舵移動1.57/1.54/1.24/1.45/1.40°（cg-var4比約3.5倍、typical横ずれ+11.2 m対+3.5 m）、persistKq035が472.7/463.9/352.6/429.2/412.3 m・昇降舵移動1.47/1.44/1.17/1.36/1.32°、persistAlpha7が472.8/463.9/352.5/429.2/412.3 mであり、slew20theta09とslew30theta09lim11は500.1/490.3/364.5/452.3/434.0 m・昇降舵移動2.63/2.57/1.86/2.37/2.25°（typical横ずれ+18.9 m）、単調重心移動併用529.9/520.9/347.3/484.1/465.3 m、slew30theta10は502.3/492.4/365.1/454.2/435.7 m・昇降舵移動2.77/2.71/1.94/2.48/2.36°、slew30theta09kq035は500.1/490.3/364.5/452.3/434.0 mであり、FDI有効無効は一致するが、いずれも測定されたpersist gate形ではなく距離の伸びに対して舵移動と横ずれが大きく悪化し、常時on assistはanalyzerで棄却済みのため同梱を棄却する。gate・probe候補（stage68 C）のquiet win15875lag011var35・win16lag011ticks14var35案2形は525.6/516.6/396.5/482.0/465.8 mでquiet-win16と、distance win199375lag01125・win19875lag0115案2形は529.5/520.5/399.2/486.2/469.9 mでdistance-win20lag01と、いずれも全天候・FDI有効無効で完全一致し、quiet-robust probe形はcg-ticks8とcontroller ID以外byte同一（探査・q_dot lag・signature ticks・early thresholdにtemplate項目がない）ため重複同梱を棄却する。stage68 Fのcg・distance・quiet win159375lag011ticks8案2形はいずれも既存文書と全天候・FDI有効無効で完全一致し、probe・adaptEnd100/1125移植の尾翼要素形は既存文書とcontroller ID以外byte同一（探査・adaptにtemplate項目がない）ため重複同梱を棄却する。既存20種は保存する。stage70検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage69数値と一致した。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef）を確認し、全20種の説明が尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可・悪化棄却）をseed 42・5天候で判定した。spanwise深部後継候補A1 kpsi29375+atau0875（stage69 E）はadapt時定数にtemplate項目がなく、転移可能部分集合（速度下限9.0 m/s・方位gain 2.9375）は537.9/527.5/402.0/487.5/468.4 m・昇降舵移動3.61/3.50/3.06/3.09/2.92°でspanwise-vf91と全天候・FDI有効無効で完全一致し、単調重心移動併用でも548.3/537.9/409.9/497.5/478.0 mで一致するため重複同梱を棄却する。A2 kpsi300+atau0875・A3 kpsi3125+atau08125転移形も全天候でspanwise-vf91と完全一致し、A4 kpsi29375+atau08125の部分集合はA1とcontroller ID以外byte同一である。均衡形改善B1 balanced+kpsi3125・B4 balanced+rtau0125転移形は541.1/530.2/401.9/488.6/468.6 mでbalanced-c96と全天候・FDI有効無効で完全一致し、B2 balanced+atau0875はbalanced-c96とcontroller ID以外byte同一、B3はB1部分集合へ落ちるため重複同梱を棄却する。CG深部特化候補persistLim6Kq035（stage69 B）はpersist gateにtemplate項目がなく、常時on近似は472.7/463.9/352.6/429.2/412.3 m・昇降舵移動1.47/1.44/1.17/1.36/1.32°（cg-var4比約3.5倍、typical横ずれ+10.2 m対+3.5 m）、単調重心移動併用522.7/512.9/332.1/475.8/457.5 m・typical横ずれ+26.4 mであり、persistTheta04Kq035近似480.2/471.1/356.6/435.6/418.4 m・昇降舵移動1.73/1.70/1.33/1.59/1.53°、persistTheta035Kq035近似476.8/467.8/354.8/432.6/415.6 m、persistKq03近似472.7/463.8/352.6/429.2/412.3 m、persistAlpha7Kq035近似472.7/463.9/352.6/429.2/412.3 m、slew15theta09・slew20theta09lim11・slew25theta09lim11・slew30theta09lim13近似500.1/490.3/364.5/452.3/434.0 m・昇降舵移動2.63/2.57/1.86/2.37/2.25°（typical横ずれ+18.9 m）、slew20theta10lim11近似502.3/492.4/365.1/454.2/435.7 m、slew20theta09kq035近似500.1/490.3/364.5/452.3/434.0 mであり、FDI有効無効は一致するが、いずれも測定されたpersist gate形ではなく距離の伸びに対して舵移動と横ずれが大きく悪化し、常時on assistはanalyzerで棄却済みのため同梱を棄却する。lag026周辺のlag026ev01625win26・lag026ev01875win26var375・lag026ev0175win25lag0255・lag026win275案2形はいずれも423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候・FDI有効無効で完全一致し、lag02575・lag02625の落とし形はcg-var4とcontroller ID以外byte同一である。gate・probe候補（stage69 C）のquiet win15875lag011ticks14thr17・win159375lag011ticks14thr17・ev01625win16lag01thr17案2形は525.6/516.6/396.5/482.0/465.8 mでquiet-win16と、distance win199375lag0115ticks11thr12875・win19875lag01125ticks11thr12875案2形は529.5/520.5/399.2/486.2/469.9 mでdistance-win20lag01と、いずれも全天候・FDI有効無効で完全一致し、quiet win16lag0105thr16875とquiet-robust probe形は既存文書とcontroller ID以外byte同一（探査・q_dot lag・signature ticks・early thresholdにtemplate項目がない）ため重複同梱を棄却する。stage69 FのadaptEnd0875kpsi3125・adaptEnd0875kpsi065625移植の方位gain形はdistance・quietとも既存文書と全天候で距離・昇降舵移動が完全一致（typical横ずれのみ-0.04/-1.02 m対-0.20 m）し、win16lag011ticks8・win15875lag0105ticks14案2形も既存文書と全天候・FDI有効無効で完全一致し、probe・kbank0375adaptEnd0875・kbank05only移植の尾翼要素形は既存文書とcontroller ID以外byte同一（探査・kbank・adaptにtemplate項目がない）ため重複同梱を棄却する。cgrobへのpersistKq035・persistTheta035常時on近似は472.7/463.9/352.6/429.2/412.3 m・476.8/467.8/354.8/432.7/415.6 mであり舵移動・横ずれ悪化のため同梱を棄却する。既存20種は保存する。stage71検証では同梱20種（既定とオートパイロット19種）×全天候（seed 42、パイロットtrim保持）を完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、最小はcg系3種の423.0/415.7/322.2/386.9/372.6 m、balanced-c96は541.1/530.2/401.9/488.6/468.6 m・昇降舵移動4.14/4.03/3.06/3.58/3.37°、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでありstage70数値と一致した。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。manifest SHA-256（全40件、制御器20文書、20 ID一意、未掲載なし）と生成契約（20種、4b4accef）を確認し、全20種の説明が尾翼のみ操作・重心パイロット操作を明記することを確認した。制御器文書と挙動は変更しない。新規候補の両案（案2形新規同梱／重複・転移不可・悪化棄却）をseed 42・5天候で判定した。CG深部特化候補persistLim6Theta035Kq035（stage70 B採用形）はpersist gateにtemplate項目がなく、常時on近似は476.8/467.8/354.8/432.6/415.6 m・昇降舵移動1.60/1.57/1.26/1.48/1.43°（cg-var4比約3.7倍、typical横ずれ+11.2 m対+3.5 m）、単調重心移動併用523.5/514.2/334.5/477.7/459.5 m・昇降舵移動3.93/3.86/1.67/3.56/3.39°・typical横ずれ+26.4 mであり、persistLim7Theta035Kq035近似は全天候で同一、persistLim6Kq0375・persistLim65Kq035・persistLim6Alpha7Kq035・persistLim6Kq0325・CmdSlew30近似はいずれも472.7–472.8/463.9/352.6/429.2/412.3 m・昇降舵移動約1.45–1.49°であり、FDI有効無効は一致するが、いずれも測定されたpersist gate形ではなく距離の伸びに対して舵移動と横ずれが大きく悪化し、常時on assistはanalyzerで棄却済みのため同梱を棄却する。lag026周辺のlag026ev01625win265・lag026ev01875win265var375・lag0255ev0175win26var375案2形はいずれも423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候・FDI有効無効で完全一致し、lag02525・lag02675の落とし形はcg-var4とcontroller ID以外byte同一である。spanwise用量細分・補償複合（stage70 E）のkpsi296875・kpsi303125・kpsi30625・kpsi300atau09375・kpsi3125rtau0125転移形はいずれも537.9/527.5/402.0/487.5/468.4 m・昇降舵移動3.61/3.50/3.06/3.09/2.92°でspanwise-vf91と全天候・FDI有効無効で完全一致し、est015・deadband002はkpsi3125部分集合へ落ちるため重複同梱を棄却する。cruise1005転移形は537.5/527.2/402.0/487.4/468.4 m・昇降舵移動3.54/3.44/3.06/3.03/2.87°でspanwise-vf91比calm・mild・challengingが悪化し、単調重心移動併用548.0/537.6/409.9/497.4/478.0 mも既存548.3/537.9/409.9/497.5/478.0 mを上回らないため同梱を棄却する。gate・probe候補（stage70 C）のquiet win159375lag011ticks13thr17・ev014375win159375案2形は525.6/516.6/396.5/482.0/465.8 mでquiet-win16と、distance win1990625・win199375lag0115ticks9案2形は529.5/520.5/399.2/486.2/469.9 mでdistance-win20lag01と、いずれも全天候・FDI有効無効で完全一致し、probe形はcg-ticks8とcontroller ID以外byte同一（探査・q_dot lag・signature ticks・early thresholdにtemplate項目がない）ため重複同梱を棄却する。stage70 FのadaptEnd0875kpsi29375・adaptEnd0875kpsi06409移植の方位gain形はdistance・quietとも既存文書と全天候で距離・昇降舵移動が完全一致し、win159375lag011ticks14案2形もcg・distance・quietとも既存文書と全天候・FDI有効無効で完全一致し、probe・kbank03125・kbank04375移植の尾翼要素形は既存文書とcontroller ID以外byte同一（探査・kbank・adaptにtemplate項目がない）ため重複同梱を棄却する。cgrobへのpersistLim6・persistLim6Kq035常時on近似は472.8/463.9/352.5/429.2/412.3 m・472.7/463.9/352.6/429.2/412.3 mであり舵移動・横ずれ悪化のため同梱を棄却する。stage72検証では同梱20種を全天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96は541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでstage71数値と一致し悪化天候はなく、FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致し、manifest SHA-256全40件・制御器20文書・生成契約20種（4b4accef）・説明の尾翼のみ／重心パイロット操作を確認した。stage71 BのpersistLim6Theta0375Kq035（CG深部特化採用形）の常時on近似は478.6/469.5/355.8/434.2/417.0 m・昇降舵移動1.67/1.64/1.30/1.53/1.48°（cg-var4比約3.9倍）・typical横ずれ+11.7 m（cg-var4 +3.5 m）であり、単調重心移動併用524.1/514.9/335.6/478.6/460.4 mもtypical横ずれ+26.4 mであるため、persist gateにtemplate項目がなく測定された形ではない常時on近似として同梱を棄却する。lim55・theta0325・kq0375・alpha7・cmdSlew15/20・slew20theta10lim11GateErr006・slew15theta10lim11・slew20theta08lim9の常時on近似も舵移動・横ずれ悪化のため棄却し、lag026周辺のgate案2形はcg-var4と全天候完全一致するため重複同梱を棄却する。stage71 Eのadapt-kpsi0.025はnoise端gainにtemplate項目がなく、転移可能部分集合（kpsi3.0・巡航10.0 m/s・速度下限9.0 m/s）は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候・FDI有効無効で完全一致し、adapt-limit0.075/0.045・adapt-kpsi0.10/0.0375も同一部分集合へ落ちるため重複同梱を棄却する。cruise10.025/10.05転移形は537.7/527.3/402.0/487.5/468.4 m・537.5/527.2/402.0/487.4/468.4 mでcalm・mildに悪化天候があるため棄却する。stage71 Cのgate案2形はquiet-win16・distance-win20lag01と全天候完全一致し、probe形はcg-ticks8とcontroller ID以外byte同一のため重複同梱を棄却する。stage71 FのpersistLimTheta常時on近似（cgrob）は476.8/467.8/354.8/432.6/415.6 mで舵移動・横ずれ悪化のため棄却し、adaptEnd0875kpsi062045/061023移植の方位gain形はdistanceでtypical −0.1 m・横ずれ悪化、quietで距離完全一致・横ずれ悪化のため棄却し、win159375lag011ticks13案2形はcg-gatet2と全天候完全一致し、probe・kbank025/05移植は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。stage73検証では同梱20種を全天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96は541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでstage72数値と一致し悪化天候はなく、FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致し、manifest SHA-256全40件・制御器20文書・20 ID一意・生成契約20種（4b4accef）・説明の尾翼のみ／重心パイロット操作を確認した。stage72 BのpersistLim6Theta0375Kq0375・persistLim55Theta0375Kq035（Q1上位）の常時on近似は478.6/469.5/355.8/434.2/417.0 m・昇降舵移動1.65–1.67/1.62–1.64/1.29–1.30/1.52–1.53/1.47–1.48°（cg-var4比約3.9倍）・typical横ずれ+11.7 m（cg-var4 +3.5 m）であり、単調重心移動併用524.2/515.0/335.6/478.7/460.4 mもtypical横ずれ+26.4 mであるため、persist gateにtemplate項目がなく測定された形ではない常時on近似として同梱を棄却する。theta03625・theta04・lim65・kq0325・cmdSlew20GateErr004・cmdSlew20GateAssist005・cmdSlew15GateBoth0606・slew20theta10lim11GateBoth0404・slew20theta10lim11GateAssist006・slew17theta10lim11GateErr004の常時on近似（slew系502.3/492.4/365.1/454.2/435.7 m・昇降舵移動2.83/2.76/1.96/2.53/2.40°・typical横ずれ+19.9 m）も舵移動・横ずれ悪化のため棄却し、lag026周辺のgate案2形（lag026ev0125win255・lag026win2675・lag026ev01625win26var375・lag026ev0175win265）はcg-var4と全天候完全一致し、lag02625・lag025875の落とし形はcg-var4とcontroller ID以外byte同一のため重複同梱を棄却する。stage72 Eのbal+adapt-kpsi0.025（均衡後継採用形）はnoise端gainにtemplate項目がなくbalanced-c96とcontroller ID以外byte同一であり、bal+k29375+adapt-kpsi0.025・bal+kpsi2.9375の方位gain部分集合は541.1/530.2/401.9/488.6/468.6 mでbalanced-c96と全天候・FDI有効無効で完全一致し単調重心移動併用549.1/538.4/409.4/497.0/477.0 mも一致するため重複同梱を棄却する。bal+cruise9.7転移形は540.1/529.4/401.9/488.2/468.5 mでbalanced-c96比calm −1.0 m・mild −0.8 m・challenging −0.4 m・near-limit −0.2 mと悪化天候があるため棄却する。深部adapt-kpsi用量（k300+akpsi0.0375、k29375+akpsi0.025、akpsi0.01875/0.0125、k29375+akpsi0.0375）の転移可能部分集合は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候・FDI有効無効で完全一致し単調重心移動併用548.3/537.9/409.9/497.5/478.0 mも一致するため重複同梱を棄却する。stage72 Cのgate案2形（quiet win159375lag011ticks12thr16875・win15953125lag011ticks14thr17、distance win199375lag0115ticks10thr125・win1996875lag0115ticks11thr12875）はquiet-win16・distance-win20lag01と全天候完全一致し、probe形はcg-ticks8とcontroller ID以外byte同一のため重複同梱を棄却する。stage72 FのpersistLimTheta0375/04常時on近似（cgrob）は478.6/469.5/355.8/434.2/417.0 m・480.2/471.1/356.6/435.6/418.4 mで舵移動・横ずれ悪化のため棄却し、win159375lag011ticks9案2形はcg-gatet2・distance-win20lag01・quiet-win16と全天候完全一致し、adapt-kpsi・robust-probe・kbank移植は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。stage74検証では同梱20種を全天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96は541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでstage73数値と一致し悪化天候はなく、FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致し、manifest SHA-256全40件・制御器20文書・20 ID一意・生成契約20種（4b4accef）・説明の尾翼のみ／重心パイロット操作を確認した。stage73 BのpersistTheta0375Tau08（Q1B上位）の常時on近似は478.6/469.5/355.8/434.2/417.0 m・昇降舵移動1.67/1.64/1.30/1.53/1.48°（cg-var4比約3.9倍）・typical横ずれ+11.7 m（cg-var4 +3.5 m）であり、単調重心移動併用524.1/514.9/335.6/478.6/460.4 mもtypical横ずれ+26.4 mであるため、persist gate・tauにtemplate項目がなく測定された形ではない常時on近似として同梱を棄却する。persistTheta0375Kq04・persistTheta04Kq0375・persistTheta0375CmdSlew20GateErr008・slew20theta10lim11Kq035（502.3/492.4/365.1/454.2/435.7 m・昇降舵移動2.83/2.76/1.96/2.53/2.40°・typical横ずれ+19.9 m）の常時on近似も舵移動・横ずれ悪化のため棄却し、lag026周辺のgate案2形（lag026ev0125win26var35・lag026win26875）はcg-var4と全天候完全一致するため重複同梱を棄却する。stage73 Eのbal+adapt-kpsi0.0125/0.01875はnoise端gainにtemplate項目がなくbalanced-c96とcontroller ID以外byte同一であり、bal+k28125+adapt-kpsi0.025/0.0125の方位gain部分集合は541.1/530.2/401.9/488.6/468.6 mでbalanced-c96と全天候・FDI有効無効で完全一致するため重複同梱を棄却する。bal+cruise9.65+adapt-kpsi0.025転移形は540.6/529.8/401.9/488.4/468.5 mでbalanced-c96比calm −0.5 m・mild −0.4 m・challenging −0.2 m・near-limit −0.1 mと悪化天候があり、単調重心移動併用548.8/538.1/409.4/496.9/477.0 mも既存549.1/538.4/409.4/497.0/477.0 mを上回らないため棄却する。深部用量（k3125+akpsi0.025/0.0375、k300+akpsi0.04375、k29375+akpsi0.04375、k300+akpsi0.025+atau0.75）の転移可能部分集合は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候・FDI有効無効で完全一致し単調重心移動併用548.3/537.9/409.9/497.5/478.0 mも一致するため重複同梱を棄却する。stage73 Cのgate案2形（quiet win159375lag011ticks11thr16875・win15953125lag011ticks12thr16875、distance win199375lag0115ticks11thr13125・win1996875lag0115ticks11thr125）はquiet-win16・distance-win20lag01と全天候完全一致し、probe形はcg-ticks8とcontroller ID以外byte同一のため重複同梱を棄却する。stage73 Fのpersist kq0375/lim55常時on近似（cgrob）は478.6/469.5/355.8/434.2/417.0 mで舵移動・横ずれ悪化のため棄却し、win159375/win15953125lag011ticks10案2形はcg-gatet2・distance-win20lag01・quiet-win16と全天候完全一致し、adapt-kpsi低用量・robust-probe・積み重ね移植は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。stage75検証では同梱20種を全天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96は541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91は537.9/527.5/402.0/487.5/468.4 mでstage74数値と一致し悪化天候はなく、FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致し、manifest SHA-256全40件・制御器20文書・20 ID一意・生成契約20種（4b4accef）・説明の尾翼のみ／重心パイロット操作を確認した。stage74 BのpersistTheta0375Tau08Thr001（CG深部特化採用形）の常時on近似は478.6/469.5/355.8/434.2/417.0 m・昇降舵移動1.67/1.64/1.30/1.53/1.48°（cg-var4比約3.9倍）・typical横ずれ+11.7 m（cg-var4 +3.5 m）であり、単調重心移動併用524.1/514.9/335.6/478.6/460.4 mもtypical横ずれ+26.4 mであるため、persist gate・tau・thrにtemplate項目がなく測定された形ではない常時on近似として同梱を棄却する。persistTheta0375Tau08Kq0375・persistTau08CmdSlew08GateErr002・slew20theta10lim11Kq0325（502.3/492.4/365.1/454.2/435.7 m・昇降舵移動2.85/2.79/1.97/2.55/2.42°・typical横ずれ+19.9 m）の常時on近似も舵移動・横ずれ悪化のため棄却し、lag026周辺のgate案2形（lag026ev015win27var375）はcg-var4と全天候完全一致し、lag02575の落とし形はcg-var4とcontroller ID以外byte同一のため重複同梱を棄却する。stage74 Eのbal+cruise9.625+adapt-kpsi0.025/0.0125転移形は540.8/530.0/401.9/488.5/468.6 mでbalanced-c96比calm −0.3 m・mild −0.2 m・challenging −0.1 mと悪化天候があり、単調重心移動併用549.0/538.2/409.4/497.0/477.0 mも既存549.1/538.4/409.4/497.0/477.0 mを上回らないため棄却する。bal+cruise9.6375・cruise9.65+adapt-kpsi0.0125・cruise9.65+vfloor9.4転移形も悪化天候があり（vfloor9.4形はcruise9.65形と距離同一でcalm舵移動が悪化）、深部k300+adapt-limit0.045/0.075・adapt-tau1.0・kbank-0.5・deadband0.02の転移可能部分集合は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候・FDI有効無効で完全一致し単調重心移動併用548.3/537.9/409.9/497.5/478.0 mも一致するため重複同梱を棄却する。stage74 Cのgate案2形（quiet win159375lag011ticks11thr17・win15953125lag011ticks11thr16875、distance win1996875thr12875・win199375lag0115ticks11thr134375・win1990625lag0115ticks11thr12875）はquiet-win16・distance-win20lag01と全天候完全一致し、probe形とdistance ticks10thr12875は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。stage74 Fのpersist tau08thr002/tau10thr001常時on近似（cgrob）は478.6/469.5/355.8/434.2/417.0 mで舵移動・横ずれ悪化のため棄却し、win159375lag011ticks8案2形はcg-gatet2・distance-win20lag01・quiet-win16と全天候完全一致し、B1積み重ね・adapt車台/akpsi切断用量・robust-probe・kbank低用量移植は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。候補のseed掃引（777・2026）と単調重心移動併用の一部、センサー効能・実機体・Web/HMDは未検証である。stage76では同梱20種を5天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96 541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91 537.9/527.5/402.0/487.5/468.4 mでstage75数値と一致し悪化天候はなかった。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した。stage75 Bのlag026 gate用量（ev0125win27var375・win26875var375・ev015win265var375）案2形は423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候完全一致し、persist thr0005・lim55thr001・cmdSlew08gateErr006・alpha65・kq0375常時on近似は478.6/469.5/355.8/434.2/417.0 m、theta04近似は480.2/471.1/356.6/435.6/418.4 m、slew20theta10lim11kq03近似は502.3/492.4/365.1/454.1/435.7 mで、いずれも測定されたpersist gate形ではなく舵移動（cg-var4比約3.9〜6.7倍）とtypical横ずれ（+11.7〜+19.9 m、cg-var4 +3.5 m）が悪化するため同梱を棄却する。stage75 Cのgate案2形（quiet win159375lag011ticks11thr17125・win1596875lag011ticks11thr16875、distance win199375lag0115ticks10thr12625・win1996875lag0115ticks10thr12875）はquiet-win16・distance-win20lag01と全天候完全一致し、静穏頑健probe形（amp0490625trap0098125eth4171875ほか3形）は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。stage75 Eのbal+cruise9.6125+adapt-kpsi0.025/0.0125転移形は540.9/530.1/401.9/488.5/468.6 mでbalanced-c96比calm・mild・challengingが悪化し、cruise9.625+adapt-kpsi0.01875形も540.8/530.0/401.9/488.5/468.6 mで悪化天候があり、cruise9.6125+vfloor9.35形は距離同一でcalm舵移動が悪化し、cruise9.6+adapt-kpsi0.01875形はbalanced-c96とcontroller ID以外byte同一のため同梱を棄却する。深部k296875+akpsi0.0375・k300+akpsi0.01875/0.03125・k300+vfloor9.15の転移可能部分集合は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候完全一致し、k300+cruise9.95転移形は538.3/527.9/402.0/487.7/468.5 mで距離悪化天候はないが昇降舵移動が4天候で悪化し横ずれも悪化し、analyzerでservo門不通過・full未測定の形の部分集合であるため同梱を棄却する。stage75 Fのpersist tau08thr001 kq035/kq0375常時on近似（cgrob）は478.6/469.5/355.8/434.2/417.0 mで舵移動・横ずれ悪化のため棄却し、win159375lag011ticks7案2形はcg-gatet2・distance-win20lag01・quiet-win16と全天候完全一致し、B1車台のみ積み重ね・adapt-tau/limit用量・robust-probe・kbank用量移植は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。候補のseed掃引（777・2026）と単調重心移動併用の一部、センサー効能・実機体・Web/HMDは未検証である。stage77検証では同梱20種を5天候で完全再飛行し、全19オートパイロットが全天候で既定rate（391.1/384.6/298.8/358.5/345.4 m）を上回り、balanced-c96 541.1/530.2/401.9/488.6/468.6 m、spanwise-vf91 537.9/527.5/402.0/487.5/468.4 mでstage76数値と一致し悪化天候はなかった。FDI有効10種は検知有効・無効が全天候およびcalm・near-limitのseed 777・2026で90/90完全一致した（候補分を含むFDI比較275件全てdiff +0.0000）。manifest SHA-256全40件・制御器20文書・20 ID一意・生成契約20種（4b4accef）・全20種説明とmanifest processingの尾翼のみ／重心パイロット操作を確認した。stage76 Bのlag026 gate用量（ev0175win26875var375・lag025875var375・ev01875win26875var375・win271875var375）案2形は423.0/415.7/322.2/386.9/372.6 mでcg-var4と全天候完全一致し、persist theta0375tau08thr001・lim55tau10thr002・lim65・cmdSlew08/10/12gateErr006/008/010常時on近似は478.6/469.5/355.8/434.2/417.0 m、slew18theta10lim11kq0325・slew20alpha85・slew20kq03125近似は502.3/492.4/365.1/454.2/435.7 mで、いずれも測定されたpersist gate形ではなく舵移動（cg-var4比約3.9〜6.7倍）とtypical横ずれ（+11.7〜+19.9 m、cg-var4 +3.5 m）が悪化するため同梱を棄却する。stage76 Cのgate案2形（quiet win159375lag011ticks11thr1725・win1590625lag011ticks11thr16875、distance win199375lag0115ticks10thr12375・win1990625lag0115ticks10thr12875）はquiet-win16・distance-win20lag01と全天候完全一致し、静穏頑健probe形4形とwin16/win20落とし形は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。stage76 Eの深部用量（k29375+akpsi0.0375、k296875+akpsi0.04375、k300+akpsi0.025+rtau0.125/est015/vfloor9.075）の転移可能部分集合は537.9/527.5/402.0/487.5/468.4 mでspanwise-vf91と全天候完全一致し単調重心移動併用548.3/537.9/409.9/497.5/478.0 mも一致するため重複同梱を棄却する。均衡細分cruise9.603125/9.60625/9.6125+adapt-kpsi0.025転移形は541.0/530.2/401.9/488.6/468.6 m、541.0/530.1/401.9/488.5/468.6 m、540.9/530.1/401.9/488.5/468.6 mでbalanced-c96比calm・mild・challenging・near-limitが悪化し、cruise9.6125+vfloor9.325形は距離がcruiseのみ形とほぼ同一でcalm舵移動が悪化し、cruise9.6125+rtau0.225形はcruiseのみ形と完全一致し単調重心移動併用549.0/538.3/409.4/497.0/477.0 mも既存を上回らないため同梱を棄却する。stage76 Fのpersist thr0005/lim55thr001 kq035常時on近似（cgrob）は478.6/469.5/355.8/434.2/417.0 mで舵移動・横ずれ悪化のため棄却し、win159375/win199375/win1996875lag0115ticks10案2形はcg-gatet2・distance-win20lag01・quiet-win16と全天候完全一致し、robust-probe・adapt-kpsi用量・kbank+probe積み重ね移植12形は既存文書とcontroller ID以外byte同一のため重複同梱を棄却する。新規同梱は0種である。既存20種は保存する。候補のseed掃引（777・2026）と単調重心移動併用の一部、センサー効能・実機体・Web/HMDは未検証である。各選択肢の説明は特性・得意・苦手を簡潔に示し、同条件ベンチマーク参考値（無風／typical天候、seed 42、重心trim保持、自動尾翼のみの実測飛行距離）を併記する。参考値は単一表 `BundledControllerKind::benchmark_distance_m` から表示する。いずれの制御器も尾翼だけを操作し、重心移動は全モードでパイロット操作である。選択は読み込んだ制御設定JSONと同じ保存経路で原文を保存し、記録headerのcontroller ID・SHA-256とPersonal Bestの比較keyは選択した文書で分離する。既定（rate）の再選択は保存した制御設定を削除して同梱既定へ戻す。

PIDの現在出力は、現在の誤差、採用済み積分寄与 $I_n$、観測の微分から計算する。

```math
u_n=K_p e_n+I_n+K_d D_n
```

- 微分時刻: 前回採用した観測から現在の観測までの時間を使う。測定値微分へ誤差の符号を適用し、時定数による一次フィルタを使う。初回・観測復帰の微分は0とする。
- 積分時刻: 現在から次の実採用状態までの物理時間を使う。部分接触はfraction相当の時間とし、fraction 0はmemory全体を保持する。
- 採用: 現在出力と候補memoryを一度計算し、RK4 stageと接触root探索で再積分しない。成功した物理区間の確定時にmemoryを一度commitし、失敗時は元のmemoryを保持する。
- anti-windup: 各段の出力飽和と下流のclamp・混合・保護・physical slewが阻害する増減方向を各PIDへ戻す。阻害方向へのI更新を止め、飽和を解消する方向の更新を認可する。
- 選択: 文書単独の検証と機体とのpair検査を分ける。文書単独で有効なら保存・選択でき、使用角が機体stop内にあることや実trimと目標範囲の整合を確認して準備・開始・Retryを認可する。

### AnalyzerAutopilot

AnalyzerAutopilotはAnalyzerのelevator-autopilot系統（slew010、exp06-g0110、距離・静穏・外乱推定・生存部門の各系統）を移植したカスケード制御である。各系統の差異はcontroller JSONのパラメータで表し、保護機構は任意項目として有効化する。任意項目を省略した文書は従来の挙動で解釈する。制御器は水平・垂直尾翼だけを操作し、パイロット位置（重心）の目標を作らない。身体位置は利用者入力と保持目標で決まる。

- 観測: 直前成功tickの真値観測`TrueStateTailObservation`を使う。合成重心高度・沈下率、現在のパイロット位置、真heading、発航方位へ射影した向かい風成分を含む。センサーノイズ・バイアス・遅延・推定器は置かない。
- 指令速度: 巡航は目標速度+offsetとし、向かい風補正を上限速度で飽和させる。フレア帯ではease-outでフレア速度へ下げる。指令速度は帯外・帯内で異なる時定数で低域通過させる。向かい風は対地速度と対気速度の差である風速を、発航時に封印したheading方向へ射影して求める。琵琶湖の315°発航でも風向によらず正しい符号と飽和になる。
- 外側ループ: 指令速度のtrim pitchを基準とし、速度誤差とフレア帯の沈下誤差からpitch指令を作る。任意項目として、対気速度微分による減衰、エネルギー高度変化率の項、持続する過剰エネルギー減衰で巡航指令速度を上げるMacCready速度調整を持つ。MacCready項はフレア近傍の高度帯でfade-inし、フレア指令速度へは作用しない。フレア沈下指令は床高度への指数減衰とし、進入時に捕捉した代表沈下率で上限を定める。進入帯では沈下項を滑らかに接続し、再進入では捕捉を更新する。巡航帯の速度下限保護とpitch指令clamp・低域通過を適用する。
- 内側ループ: 姿勢・角速度フィードバックと指数減衰参照追従（exp06系統はλ=0.6 /s、指令速度feedforwardなし）を選ぶ。指令slewと昇降舵clamp ±0.19 radを制御器内部に持つ。迎角ガード閾値は文書が定め、閾値超過ではgain 6.0の昇降舵下限が働く。任意項目として、大きなピッチ逸脱で指令slew上限を緩和する機構、機首下げ姿勢誤差で姿勢gainを増す機構、ガード下限のcapと機首下げ時のガードfadeを持つ。
- トリム: 準備時に選択機体のtrim表を指令速度ごとに解き、trim pitchとtrimパイロット位置を封印する。trimが解けない低速側の行は除き、表の下端でclampする。alpha探索区間はcontroller JSONの`trim.alpha_bounds_rad`が定める。トリムfeedforwardは現在のパイロット位置を観測し、trim位置との差を昇降舵で補償する。固定重心を前提としない。巡航帯の低帯域トリム積分が定常trim誤差を吸収する。外乱推定を有効にした文書では同じ状態が外乱推定値となり、広いclamp・速い更新・広い速度誤差gateで未知の合成重心ずれを吸収し、推定値の増大に応じて指令slew上限を緩和する。
- 方位保持: AnalyzerHeadingHoldは発航時headingを封印した目標とし、方位誤差とyaw角速度から方向舵指令を作り±0.06 radでclampする。利用者の旋回入力で目標方位は移動しない。Analyzer生存系統の弱い方位gainと方向舵低域通過はセンサー方位誤差への対策であり、真値観測の組込み文書では方位gainをslew010・exp06-g0110・guardkq-cruise87・cruise87-slew009-flare05・dob・turb212・quiet1・turb231で既定の0.6、quiet-relerr14・ev015・quiet-ev015・distance-win20lag01・quiet-ev015-exact・quiet-win16で1.0、spanwise-vf91・balanced-c96で2.75、cg-var4・cg-ticks8・cg-gatet2で0（方位保持なし）とする。spanwise-vf91の方向舵低域通過は0.1 s、balanced-c96は0.25 sである。方向舵低域通過は任意項目として残る。Analyzer生存合成turb231+hest1の方位融合推定と垂直風推定もセンサー誤差への対策であり、真値観測では推定対象が存在しないため組込み文書へは持ち込まず、転移可能なMacCready推定時定数の短縮（2.5 sから0.8 s）だけをturb231文書へ反映する。フレア指令は任意項目として、濾波高度の最小値を保持する単調参照とフレア帯専用のpitch指令時定数を持つ。
- 保護選択: `protection`任意項目で迎角ガード・速度下限保護・昇降舵逆接続検知（FDI）をJSON選択できる。省略時の既定は従来挙動（ガードと速度下限は有効、FDIは無効）であり、既存文書の挙動は変わらない。quiet-relerr14はFDIを明示的に無効化し、ev015・quiet-ev015・cg-var4・distance-win20lag01・quiet-ev015-exact・cg-ticks8・cg-gatet2・quiet-win16・spanwise-vf91・balanced-c96は案2 protection template形として真値文書でもFDIを有効化する（真値飛行は無効形と完全一致する）。cg-var4とcg-ticks8とcg-gatet2は尾翼ダンパのみのため迎角ガードと速度下限保護も無効化する。センサー観測の文書は証拠フロア（ev01=0.1 s、ev015=0.15 s、ev02=0.2 s）・検知窓・位相モード・hold-aware jump・需要分散フロアをJSONで選択してFDIを有効化できる。同梱案2形の証拠フロア・検知窓・位相モードはev015・quiet-ev015が0.15 s・2.7 s・2、distance-win20lag01が0.2 s・2.0 s・0、quiet-ev015-exactが0.15 s・1.5 s・0、cg-var4が0.2 s・2.7 s・0、cg-ticks8が0.2 s・1.8 s・0、cg-gatet2が0.15 s・2.0 s・0、quiet-win16が0.15 s・1.6 s・0、spanwise-vf91とbalanced-c96がev015と同じ0.15 s・2.7 s・2である。需要分散フロア`min_demand_variance_rad2`（既定0で無効、ev015・quiet-ev015は0、その他の案2形は4e-4 rad²）は指数重み需要分散がフロア未満の間は証拠を数えず、ほぼ一定のダンパ需要による誤検知を抑える。FDIはAnalyzerの相関検知器そのものではなく同じパラメータ語彙を持つtemplate水準のゲートであり、検知はラッチして内側ループ指令の符号をtrim feedforward中心に反転する。stage53検証では、既存同梱文書へlegacy protectionを明示した飛行がcalm全9種とnear-limitのturb231・quiet-relerr14で距離・舵移動とも省略時と完全一致し、ev015有効化もturb231・quiet-relerr14の真値全天候で無効時と完全一致した。センサーABI2観測の合成pitch plant（20 seed）ではev015が逆接続をturb231で16/20（中央値0.64 s、誤検知1/20）、quiet-relerr14で18/20（0.86 s、誤検知0/20）検知し、FDI無効時は両者0/20であった。stage54ではev015・quiet-ev015・cg-var4を案2形で同梱し、検知有効形の真値飛行が全天候・seed掃引（calm/near-limit、3 seed、両基底）で無効形と完全一致することを確認した。案1真値設定形は既存turb231・quiet-relerr14文書と挙動が重複するため新規同梱せず、既存10種は保存する。stage55検証（seed 42、パイロットtrim保持、全13種×全天候）ではhands-off 391.9/385.3/299.3/359.2/346.1 mに対しev015は1.33–1.34倍、quiet-ev015は1.32–1.35倍、cg-var4は1.08倍（+23〜+31 m）であり、新規3種のFDI有効・無効は全天候で完全一致した。方位gainはtypicalでのみ効き、0.3では横ずれがev015 +13.9 m・quiet-ev015 +7.4 mへ悪化し、1.0で−0.3/−0.2 m、1.5で+0.1/0.0 m、距離は1.0と1.5で同一であるため1.0を維持する。cg-var4へ単調な重心移動（trimから後方25%へ5–45 sで移動し保持）を併用すると516.0/507.3/307.1/470.8/451.9 m、昇降舵移動0.81–1.37°となり、trim保持比+93/+92/−15/+84/+79 mでtypicalのみ悪化する。後方50%・75%の単調移動は昇降舵移動10–22°を伴い大幅に悪化するため棄却する。センサーABI2観測の合成pitch plant複製（100 seed、定常pitch指令・初期pitch偏差±0.05 rad・gust付き）では案1（FDI無効）は健全・逆接続とも0/100、案2（ev015有効）は逆接続100/100（中央値0.63–0.66 s）を検知する一方、健全でも52–53/100が誤ラッチした。hold-aware jumpを無効化すると健全0/100・逆接続96–98/100、需要分散フロア4e-4 rad²では健全0/100・逆接続91–94/100（中央値1.49–1.58 s）、積閾値1e-3では健全0/100・逆接続95–97/100となり、誤検知機序はhold-awareな証拠保持と低い積閾値の組合せである。ただし複製plantはstage53の合成plant（誤検知1/20・0/20）と条件が異なるため、同梱文書のFDI設定は変更せず、実plantでの再測定を要する。実機体・実センサーでの検知効能とWeb/HMD表示は未検証である。推定器（方位融合・垂直風）と弱い方位保持はセンサー誤差への対策であり真値文書へは持ち込まない。
- 混合: slew010とexp06-g0110の混合比Aは1.0とし、混合・自動では制御器指令をそのまま使う。その他の同梱オートパイロット文書のAは0.5とし、混合では利用者指令と制御器指令を半分ずつ混ぜ、自動では制御器指令をそのまま使う。手動では利用者指令を使う。文書の迎角soft保護は広い運用帯とし、オートパイロット内部の迎角ガードfloorが失速保護を担う。
- 結果分析の参照曲線: 同梱20制御器とhands-off（手動・尾翼中立入力）の参照飛行を、プレイヤー飛行と同一の機体・天候・seedで生成し、結果グラフへ重ね描く。パイロット位置はプレイヤー飛行の記録済み重心移動指令をtickごとに再生し、記録終了後は最後の位置を保持する。重心軌跡を実測条件として固定し、尾翼制御だけを比較する。表示条件と生成規則は[ゲームプレイとUI](gameplay-and-ui.md)のAnalysisとReplayに従う。

## 外部controller

- 入出力: Wasm・SITL・HITLは共有観測と設定を受け、水平・垂直尾翼の最終要求角を返す。hostは有限値を認可し、同じ物理stop/slewへ渡す。組込みのPID・mix・迎角/身体guardは外部出力へ重ねて適用しない。UIは外部制御時の迎角保護を「なし（外部制御）」と表示する。Initの要求mode符号はManual=0、Shared=1、Automatic=2、Assist=3とする。ABI 2の初期設定はPIDテンプレートだけを運ぶため、AnalyzerAutopilot・AnalyzerHeadingHold文書と外部実行の組合せは準備時に明示的に拒否する。
- 観測: Evaluateは真値ではなく生センサー観測`SensorFrame`を渡す。これはanalyzer部門と共有する単一の観測契約であり、別系統の観測は作らない。ジャイロq/r、姿勢pitch・heading、ピトー対気速度、測距高度、向かい風推定入力、鉛直比力、レールエンコーダのパイロット位置、尾翼角エンコーダと操縦需要を含む。各channelはanalyzerの代表実センサー条件（stage 2）と同じバイアス・ノイズ・遅れ・欠落を持ち、バイアスは飛行seedから抽選する。frameは50 Hzで更新し、間は保持する。沈下率と迎角はセンサーが測らないためslotを持たず、推定は制御器側の仕事である。向かい風は測定ピトー速度と遅延GNSS対地速度から求め、風の真値は使わない。
- 候補と履歴: Evaluateは未採用候補である。物理採用後のAcceptedに実時間と実hardwareを返し、協調sample guestが同じ区間だけ積分・D履歴をcommitする。0秒・取消ではguest履歴を保持する。任意の外部firmware内部をhostがrollbackする契約は置かない。
- SITL: 応答待ちのtick予算を保持し、EvaluateとAcceptedは各要求の発行から5秒以内に応答を受理する。一時停止中も発行時の期限を保ち、期限超過をDeadlineMissedとして記録する。
- 障害処理: Wasm/SITL faultは接続を有界に終了し、中立要求を共通hardwareへ渡して飛行を継続する。
- 実行policy: SITLの有界応答はpolicy 2、組込み・Wasm・HITLはpolicy 1で比較条件を識別する。保存済みのSITL policy 1記録は元の実行identityで読み込む。
- HITL: Frameは描画と生観測を通知し、ownerが認可したWakeと完了だけで100 Hzの物理採用を進める。期限超過・切断は最後の採用境界で飛行を終了し、採用済みstate/recordを巻き戻さない。
- Pauseと終了: AwaitEvaluateは同sequenceの取消Accepted/ACKで解決してから次Evaluateを送る。AwaitAcceptedは既に採用した境界の通知を完了する。Finishを一度送り、ACKまたは100 msの終了期限後にCloseを一度要求し、Closed後に資源を回収する。

### 仮想重心センサー境界

- 身体位置需要は入力ownerだけが作る。`PilotPositionDemand`がその境界型であり、キーボード・ゲームパッド・タッチ・専用コントローラ機器の需要はこの型でtickへ入る。
- 制御器出力は尾翼角だけである。組込みの`TailControlCommands`と外部の`TailIncidenceRequest`には重心・身体位置のfieldが無く、制御器は身体目標を能動的に作れない。この性質は出力型の網羅的分解試験で固定する。
- 迎角guardの身体目標絞り込みは保護として残る。guardは入力ownerの需要をtrim側へ狭めるだけであり、新しい需要を作らない。

## actuatorと区間の採用

- 整数tick $k$ のstateは前区間の保持値 $\delta_k$ を持つ。
- 入力 $k$ による更新値 $\delta_{k+1}$ は区間 $(k,k+1]$ の全RK4 stageへ保持する。
- 正の接触fractionでは更新incidenceを保存し、fraction 0では直前incidenceを保持する。
- Replayのexact sampleは保存値、区間内点は終端側sampleの保持incidenceを返す。
- 入力から連続したactuator軌跡を推測しない。

### 局所迎角差と尾翼角の評価

- Manual・Assist・Shared・Automaticの全てで、指令合成・slewから導いた保持incidenceを一度採用し、全RK4 stageと公開stateで同じ値を評価する。
- 局所迎角差と尾翼角の合計が通常域を超える場合は、[共有空力の全域継続](flight-dynamics.md#通常流域と全域継続)によって局所線型式からplate荷重へ滑らかに移る。
- 公開stateは非接触時のweighted endpoint、接触時の同時刻terminal stateである。風の領域外・非有限計算等の失敗は元のcause/site/stageを保持し、最後の有効stateとrecordを保持する。
- endpointの直接評価はstageを`None`とし、Fourth stageと区別する。

### 迎角と身体目標のsoft保護

- `TailAngleOfAttackGuard`は検証済みprofileに保持するoptional policyである。
- 公開Playableの設定はdatum alpha運用帯[-0.09,+0.09] rad、身体目標の絞り込み開始割合0.5、preview 1.0 s、pitch gain 1.6 sとし、基準alphaはtrimのdatum alphaである。
- Manual・Assist・Shared・Automaticに同じpolicyを適用し、元の指令合成、q/r gain、slewを維持する。
- これらは通常運用帯へ操縦を補助する合成controllerの設計値である。

- guardはdatum $O$ で同じ風場を評価し、対地速度から風を引いてbodyへ変換した速度の`atan2(down, forward)`を使う。
- HUD・record telemetryが示す合成重心 $G$ のalphaとは区別する。
- 風・数学評価が不能、またはdatum alphaが未定義の場合は予測を適用せず、実RK荷重の元の型付きエラーを保持する。

混合要求を一度だけ評価し、現在のdatum alphaから許容q帯を求める。

```math
q_{lo}=\frac{-0.09-\alpha_O}{1.0},\qquad q_{hi}=\frac{0.09-\alpha_O}{1.0}
```

physical elevator要求を、このq帯に対応する`gain × (observed q - allowed q)`のincidence区間へ投影して既存slewを適用する。
rudder要求はこのalpha policyで変更しない。

- 身体目標は初期trim位置を基準とし、危険側のbiasだけを連続的に絞る。
- 後方biasはnose-up・alpha増加側、前方biasはnose-down・alpha減少側である。
- 上側riskは`alpha + preview × max(q, 0)`、下側riskは`alpha + preview × min(q, 0)`とする。
- 絞り込みの開始点はcontroller JSONの`pilot_position_onset_fraction`が定める。開始点はtrim alphaから各運用端までのheadroomへこの割合を進めた位置であり、開始点から運用端までの間で残すbias係数を1から0へ下げる。同梱設定の0.5はheadroomの後半を意味する。
- 運用端ではtrim targetへ戻す。
- 反対側の身体目標は変更せず、固定normalized capを追加しない。

- effective targetへの移動は身体の加速度policyとRK4で行い、身体stateを直接変更しない。
- tick stateはguard投影前の要求位置と、投影後のeffective targetを別々に保持する。
- 次tickの解決は保持した要求位置を基準とし、guard候補の射影値を新しい進行量の上限として使う。
- `Set`の元normalized要求、`Hold`、manual intent、desired rate、manual/FBW/mixed要求をrecordに保存する。
- 実stateと`resolved_pilot_position_target_m`は採用したeffective targetを保持する。
- `Hold`は保持した要求位置と、認可済みの保護停止を継続する。
- 保護による進行上限が実速度の停止可能位置より手前になる場合は、有限停止certificateが返す停止位置まで制動して保持する。
- 停止保持は同じ長押しのSetやHoldで継続し、入力ownerが認可した新しい操作で再評価する。J/Lはfresh press、gamepadは既neutral・pickupで取得した操作を認可する。保護停止後のgamepadは停止位置のpickupを経て再取得する。
- 逆入力は現在の制動を完了してから新しい方向へ進む。位置・速度は保持加速度の運動で更新する。
- 飛行中の目標表示は保持需要とし、保護中は「保護制動」「保護停止」を示す。Replayは記録された適用目標を表示する。

- previewはalpha変化をqから近似する。
- 空間風・flight-pathの連成、独立したyaw域、任意の将来入力に対する安全は保証しない。
- 保護後も全RK4 stageと公開endpointの元の荷重検査を適用し、失敗時はlast valid stateと元のsite/cause/limit/stageを保持する。

## 移動質量の力学

- パイロットの身体移動は機体前後方向の1自由度とする。
- 機体構造の固定datum $O$ から主翼・尾翼・接触点・眼位置と、機体単体CG位置 $r_a$ を保持する。
- 機体は剛体、パイロットは機体に対して回転しない質点である。
- 相対位置 $x_p$、速度 $\dot x_p$、加速度 $\ddot x_p$ を扱い、質量・固定高さ・範囲・最大速度・最大加速度・初期状態は検証済み`AircraftModel`へ含める。

機体質量 $m_a$、パイロット質量 $m_p$、固定高さ $z_p$、位置 $r_p^B=(x_p,0,z_p)$ から合成重心を導出する。

```math
M=m_a+m_p,\qquad h=m_a r_a^B+m_p r_p^B,\qquad r_G^B=\frac{h}{M}
```

datumまわりの機体固定慣性を $I_{a,O}$ とし、平行軸の定理で合成慣性を求める。

```math
I_G=I_{a,O}+m_p\left(\lVert r_p\rVert^2 I_3-r_p r_p^T\right)
       -M\left(\lVert r_G\rVert^2 I_3-r_G r_G^T\right)
```

固定点 $i$ は $r_{Oi}^B$ を保持する。積分状態はdatumの位置・対地速度、姿勢・角速度、$x_p,\dot x_p$ とする。

```math
p_i^N=p_O^N+R_{NB}r_{Oi}^B,\qquad p_G^N=p_O^N+R_{NB}r_G^B
```

```math
v_i^N=v_O^N+R_{NB}(\omega^B\times r_{Oi}^B),\qquad
v_G^N=v_O^N+R_{NB}(\omega^B\times r_G^B+\dot r_G^B)
```

- これらは点の運動学的関係であり、移動後の重心へ固定形状の原点を追従させない。
- 合成重心位置・対地速度を指定する発進条件は、身体状態・姿勢・角速度からdatumへ逆変換し、身体範囲を検証する。
- 対地速度の入力に風を暗黙加算しない。

### 運動量収支

$v_O^B=R_{NB}^Tv_O^N$、$\dot r_p^B=(\dot x_p,0,0)$ とし、内部質量の相対運動を運動量へ含める。

```math
P^B=Mv_O^B+\omega^B\times h+m_p\dot r_p^B
```

```math
H_O^B=I_{a,O}\omega^B+m_a r_a^B\times v_O^B+m_p r_p^B\times(v_O^B+\omega^B\times r_p^B+\dot r_p^B)
```

外力 $F^B$ とdatumまわりの外部モーメント $M_O^B$ は、重力を含む全質量要素・作用点から評価する。
移動原点の角運動量収支には原点輸送項を含める。

```math
\dot P^B+\omega^B\times P^B=F^B,\qquad
\dot H_O^B+\omega^B\times H_O^B=M_O^B-v_O^B\times P^B
```

- 各RK4 stageで $x_p,\dot x_p,\ddot x_p$ を評価し、収支を連成して並進・角加速度を解く。
- 内部駆動力を外力へ重複計上せず、重心と慣性だけを更新する準静的近似を使用しない。
- 各stageは質量・慣性・位置・速度・加速度の有限性と、連成行列の数値的可逆性を検査する。
- 失敗時は型付きエラーだけを返し、部分更新を公開しない。
- 内部駆動がエネルギーを投入できるため、身体移動中の機械的エネルギー保存は要求しない。

$m_p=0$、身体静止、無外力時の全運動量・角運動量、一般3次元姿勢の連成を検査する。
[縦運動の参照式](https://github.com/tokutori/simulator-prototype-1/issues/1)は平面運動の資料であり、一般6DoFへの適用は上記の収支で個別に検証する。

## 身体の目標位置と停止policy

- `TailPilotPositionCommand`は新しいnormalized inputの`Set`と、前tickの保持要求を使う`Hold`を排他的に表す。
- `TailPilotPositionMapping`は[-1,0,1]を機体JSONの[最小位置,trim,最大位置] mへ区分線型に写像する。逆写像も同じ物理範囲を使い、trimが端点に一致する場合の中立入力を0とする。
- 新しいflightの保持targetはtrim、中立inputもtrimとする。
- 欠損・切断の`Hold`は保持中の要求位置を名目要求とする。
- 速度・加速度・移動範囲は身体policyが検証し、位置の瞬間的な変更を禁止する。
- 公開モデルの最大速度0.3 m/s・最大加速度0.8 m/s²と機体値は[Playable仕様](flight-dynamics.md#公開playableモデル)に従う。

目標との距離を $d=|x_t-x|$、最大加速度を $A=a_{max}$、最大速度を $v_{max}$、刻みを $h$ とする。

```math
v_t=\operatorname{sgn}(x_t-x)\min\left(v_{max},\sqrt{2Ad}\right)
```

- 要求加速度は $(v_t-\dot x)/h$ を $[-A,A]$ へ制限する。
- 目標方向の停止位置が目標へ到達している場合は最大制動を要求する。
- 目標方向へ運動中は、1 tick後の移動量と終端速度の標本化停止距離（次節の $S_h$）の和が残距離と一致する加速度を二分で求め、要求する。
- 停止多様体へ乗った身体は制動証明の系列により目標で正確に静止し、到達時の超過と速度反転を生じない。
- 最大制動でも多様体を超える状態では最大制動を要求し、最大加速でも多様体へ届かない状態では停止曲線速度へ追従する。
- 目標誤差と現在の連続停止距離がともに $Ah^2/2$ 以下なら、近傍の要求終端速度を $w=(x_t-x)/h-\dot x/2$ とする。
- 次tickに $-w/h$ を適用すれば目標で静止する2 tickの運動学から得られる。
- この要求も速度・加速度上限と安全検査を通す。
- 1 tick幅を位置のdead zoneにせず、policyの刻みを100 Hz tick以下とする。

各tickの加速度は全RK4 stageへ保持する。パイロットの位置・速度はstage時刻 $0,h/2,h/2,h$ と終端 $h$ に対して、同じ一定加速度の解析解を使用する。

```math
x(t)=x+\dot x t+\frac{at^2}{2},\qquad v(t)=\dot x+at
```

- 他の6DoF状態は通常のRK4で積分する。
- pilotのstage位置をEuler予測し、境界内で停止する軌跡を範囲外にする処理は使用しない。
- 終端位置・速度に加え、$0<-\dot x/a<h$ の場合はtick内極値を検査する。
- 受理候補の終端stateには、次節の有限停止証明を要求する。
- 証明できない要求加速度は、現在stateの証明済み制動加速度へ二分して近づける。
- 二分列が有限な`f64`上で端点に一致した時点で終了する。
- 位置・速度のclampや範囲判定の許容差を追加しない。

### 保持加速度による有限停止証明

速度の絶対値を $v$、$r=v\bmod Ah$ とする。
速度符号を反転せずに最大制動を繰り返し、最後のtickを $-\dot x/h$ で停止する系列の距離は次式となる。

```math
S_h(v)=\frac{v^2}{2A}+\frac{r(Ah-r)}{2A}
```

- この距離を確保できない場合、最大制動後の残速度 $r$ から終端速度 $-w$ へ反転する1 tickと、次の停止tickを検討する。
- 元の進行方向を正とすると、反転tickの加速度は $-(r+w)/h$、最大前進量は $r^2h/[2(r+w)]$、停止までの変位は $rh/2-wh$ である。
- $r+w\le Ah$、反転後の速度上限、反対側境界、tick内極値を同時に検査する。
- 最大反転速度が反対側境界を超える場合は、極値が安全な最小制動加速度を二分探索する。

- 閉形式は制動候補の生成に使用する。
- 停止証明では積分器と同じ`f64`解析運動を反復し、全held stepの範囲・速度を検査して速度0への到達を確認する。
- 実数上で等価な停止距離でも演算順序で丸めが異なるため、閉形式だけで可回復性を保証しない。
- 制動時は近傍の有限な転回点を基準として位置を評価し、微小加速度で遠方の転回点から桁落ちする場合は通常の二次式を使用する。

- 証明上限は4096 held stepである。
- 100 Hzでは40.96秒に相当し、substepでも同じstep数を上限とする。
- 計算費用を有限にする数値policyであり、機体の調整項目を追加しない。
- `f64`上で加速度が速度を減少させない場合も適用範囲外とする。
- 受理指令の終端は同じ有限停止証明を持ち、証明済み制動の次stateは検査済み系列のsuffixを持つ。
- 同じ機体モデル・刻みの下で後続policyも受理可能なstateを保つ、という帰納関係を使用する。

- 初期の連続停止位置 $x+\operatorname{sgn}(\dot x)\dot x^2/(2A)$ が移動限界を超える場合は`PilotMotionUnrecoverable`とする。
- 連続停止位置が範囲内でも、保持加速度・反対側境界・丸め・4096 step以内の系列を得られない場合は`PilotMotionOutsidePolicyDomain`とする。
- 停止距離の非有限演算も数値適用範囲外である。
- 後者はこのpolicyの範囲を表し、あらゆる保持加速度制御で停止不能だと判定するものではない。
- 狭い移動範囲の静止状態からの目標追従にも同じ検査を使用する。

## tickの実行と記録

- `advance_tail_flight_tick`は直前成功stateのq/rから制御を一度評価し、更新incidenceを全stageへ保持する。
- hybrid荷重はphysical incidenceを直接使い、身体policy・移動質量・積分器・接触探索を共有する。
- `advance_tail_flight_tick_with_contact`は接触時に同時刻のfractional terminal sampleだけを返す。
- fraction 0では直前incidence/target、正fractionでは更新値を保持する。

- `advance_tail_flight_tick_with_contact_report`は同一評価の`TailControlCommands`と入力を成功outcomeへ付ける。
- normalized intent、body q/r target、manual/FBW/mixed要求、実incidence、保持身体目標を区別し、record側で制御を再計算しない。
- fraction 0のreportへ未適用の新controlを保存しない。
- 正fractionと整数tickは当該区間の適用controlを返す。
- 制御・身体policy・荷重・接触の失敗で部分stateをcommitしない。

- `TailFlightScenarioParameters`はComposite-CG launch/contact検証からtick-zero stateを作る。
- `TailFlightScenario`は借用したhybrid荷重・風、trim、接触点、courseを固定し、software profileを機体定義から分離する。
- `GameSession`は同じtick stateを保持し、記録・telemetryの成功後だけ整数tickを公開する。
- 失敗stageのstate・incidence・身体target・入力を公開せず、直前成功stateをResultとrecordへ確定する。
- 空力envelopeと有限風のOutsideGridはOutOfValidEnvelope、非有限値・算術・policy等はFatalSimulationErrorとして区別し、元のcauseをfinalizationへ保存する。
- 失敗tickのsampleは追加しない。

- 共有`HybridSessionPreparation`は検証済み機体・surfaceを所有し、同じ登録風場を使うscenarioと解決済みprofile・course・difficultyを構築する。
- 自己参照やleaked storageを使用しない。
- Web/WASMとNativeは同じ準備・実行処理へ接続する。
- Briefing以後の設定を固定し、controllerのID/version・rate上限・gain・slew・迎角guardと、実際のauthorityを保持する。
- 初期化・Resume・入力機器の再取得は、同じsealed mappingで保持目標を逆写像した`pilot_position_target_normalized`を使う。
- trimを0、両端を±1とし、trimと端点が同じ場合は同じphysical targetを0へ正規化する。
- 現在の身体位置から目標を推測せず、元の`Hold`/`Set`要求とresolved effective targetを区別する。

- seedはlow/highの32 bit値で正確に渡す。
- WASMのframe入口はキー遷移と生Gamepad軸・接続世代を受け取り、appの共有規則がsealed rate上限への写像と各tick直前の確定targetへの積分を行う。offlineのWeb/Native比較も同じframe観測を使用する。
- snapshotのphase/frame、physical incidence、身体状態、CG telemetry、terminal stamp/causeの整合は[データ形式](data-and-formats.md)に従う。
- 保存値を再シミュレーション・再制御して表示しない。

- Webの`TailSessionPort`と`TailFlightController`は単一のfacade ownerのresourceを使う。
- 入力・reset・snapshot同期・描画の失敗は共有driverへ通知し、最後の物理状態を保持する。新しい飛行の準備と表示bindingの再構築で実行を再開する。
- Scene退出とBFCache退避ではcontrollerを停止し、最終teardownとowner置換でresourceを解放する。
- 古い非同期結果はowner/query generationで拒否し、同じscenario/seedでも異なるresource世代を混同しない。
- 同じrecordのclock・seek・再生速度更新と、Retry・設定変更・archive開閉・disposeによるrecord source変更を区別する。
- 所有・effect・queryの契約は[アーキテクチャ](architecture.md)、保存形式・Summary・Replayは[データ形式](data-and-formats.md)へ集約する。

## 入力機器と引継ぎ

- 身体の論理指令はdatum上の目標前後位置とする。
- キーボードは保持時間を固定tickで積算し、解放時に目標を保持する。
- キーリピート回数や描画frame数を使わない。
- 飛行準備のキーボード操縦設定で、パイロット目標位置の移動速度を0.1・0.2・0.4・0.8 m/sから選択する。既定値は0.4 m/sとする。
- 舵要求は100 Hzの物理tickで中立から最大へ進む。所要時間は0.1・0.25・0.5・1・2秒（既定0.5秒）、応答曲線は線形またはsmoothstep、要求上限は25・50・75・100%（既定100%）を選択する。
- キー解放時は同じ速度で中立へ戻り、逆方向への入力は中立を通過する。両方向同時押下は中立要求とする。Pause・focus喪失・入力無効化では要求を即時退役し、新たな押下を要求する。
- キーボードの上下軸は直接方式を既定とし、飛行設定から反転方式を選択できる。直接方式は↑ / Wが機首上げ、反転方式は↓ / Sが機首上げになる。左右旋回・重心移動・タッチ・ゲームパッドはそれぞれの方向対応を使う。
- 応答時間・曲線・要求上限・パイロット移動速度と上下軸反転は利用者設定として保存し、Webの再読込・Nativeの再起動後に復元する。読込み失敗時は既定値で起動し、保存失敗時は今回の設定と未保存の案内を保持する。選択し直すと保存を再試行する。
- 設定は飛行準備時に固定し、同じ条件での再試行でも保持する。飛行記録には適用済み要求を保存し、Replayで応答処理や反転を再適用しない。
- ゲームパッドの校正済み身体軸は範囲内の絶対目標位置へ写像し、中立は校正済みの中立位置を指す。

- キーボードの応答設定と、標準ゲームパッドの固定binding・軸方向・dead zoneを区別する。個別binding・校正の変更操作は提供しない。
- 論理舵指令と身体目標は別fieldへ保持し、舵角・姿勢目標・角速度目標を曖昧なpitch値へ混在させない。
- Web・Nativeの直接方式はArrowUp / Wが機首上げ、ArrowDown / Sが機首下げ、ArrowLeft / Aが左旋回、ArrowRight / Dが右旋回、J / Lがパイロットの前後移動である。物理キーごとに押下・受理を保持し、同じ方向のキーは一つでも受理中なら要求を維持する。相反する方向の同時保持は中立要求とする。
- ゲームパッドは割り当てたnose-up・right-turn・身体軸だけを読む。
- キー解放は`Hold`、取得済みゲームパッドの身体軸は`Set`とする。

- 入力は舵チャネル（nose-up・right-turn）と重心チャネル（身体目標）に分ける。各チャネルの所有者は1つとし、所有者はチャネルごとに独立に決まる。機器は両チャネルを持つ場合と、片方だけを持つ場合がある。
- チャネルの取得は他チャネルの所有者を解除しない。J/Lの押下は重心チャネルだけを取得し、ゲームパッド操舵は継続する。舵キーの押下は舵チャネルだけを取得し、ゲームパッド身体軸は継続する。
- 重心チャネルの競合時だけ、ゲームパッド身体軸はpickup再取得を要する。競合した所有者の解放後、身体軸が保持目標を横切った次のtickから位置を指示する。
- 切断・非表示・overlay移行時は対象チャネルの保留中の押下・軸値を破棄する。
- 身体目標は直前の有効値へ保持し、再接続時は中立確認と明示的な再取得を要求する。
- 絶対位置軸への切替では目標との不連続を防ぐpickupを行う。
- Menuイベントを同じtickのFlight指令へ転用しない。
- 標準mappingと未対応機器の個別bindingを区別する。

### 画面タッチの操縦

- 縦向き・横向きのScreen表示で、タッチ入力を利用できる飛行中に左の操縦スティックと右の重心スライダーを表示する。縦向きでは飛行操作バーの上に操縦領域を置き、その上へHUDを配置する。HMD・Phone VRの操縦入力はそれぞれの既存機器を使用する。
- 操縦スティックは触れた位置を原点とし、上・下を機首上げ・下げ、左・右を左右旋回へ写像する。共通入力ownerがdead zoneと範囲制限を適用し、指を離すと舵要求を中立に戻す。
- 重心スライダーは身体の目標位置を指定する。新しい接触では保持目標の点を取得または横切った次のtickから位置を指示し、保護停止中の取得基準には停止位置を使う。
- 保護停止後は同じ指の移動方向を反転すると、その位置を新しい操作起点として、停止目標から指の移動量に応じた位置を指示する。停止動作が完了すると身体の移動を再開する。
- スライダーのつまみは取得中の指の位置を示し、指を離すと最後に保持した身体目標の位置へ戻る。再び触れる際は保持目標とのpickupを行う。
- 2つの領域は指IDを別々に捕捉する。片側の解放・取消はその領域だけを退役し、領域外のドラッグは視点移動へ渡す。
- タッチのスティックとスライダーは独立したチャネル所有者である。スティック取得は舵チャネルだけ、スライダー取得は重心チャネルだけを取得し、他チャネルの所有者は継続する。片側の解放・取消はそのチャネルだけを退役する。
- 新しい舵キー押下はタッチスティックだけを、J/L押下はタッチスライダーだけを退役し、古い指の移動では再取得しない。中立確認後のゲームパッド舵操作はタッチスティックだけを引き継ぐ。ゲームパッドの身体軸は引き続きpickupを必要とする。
- Pause・focus喪失・非表示・画面や表示方式の変更で捕捉を終了し、再開後は新しい接触を要求する。メニューの接触は操縦へ転用しない。
- 配置、指原点・軸値、身体目標の選定と再取得は共有Rustが所有する。両描画adapterは生の指ID・段階・位置・矩形を通知し、共有の表示値を反映する。

### ゲームパッドの接続とpickup

- 選択接続は`{ slot_low, slot_high, generation }`の32 bit整数で識別する。adapterはOS/browserの機器識別子と接続・切断世代をこの型へ写像する。
- 選択中の接続を維持し、小さいindexの追加で切り替えない。
- 未選択時と選択接続の消失時だけ、取得配列の先頭から候補を選ぶ。
- 同じindexの再利用も中立待ちへ戻す。
- 製品ID、入力timestamp、pollごとのobject同一性を接続識別へ使わない。
- これは[Gamepad API](https://www.w3.org/TR/gamepad/)のindex・イベント契約に基づく。

- 取得状態は舵チャネルと重心チャネルで独立に持つ。舵は未選択・中立待ち・有効、身体軸は未選択・中立待ち・pickup待ち・有効の直和型とする。
- 舵軸の中立確認前は舵0を返し、身体軸の取得はその影響を受けない。
- 中立後は舵mappingを受理し、身体軸はpickup成立まで保持する。
- 身体軸の絶対mappingが保持目標に一致するか、前後sampleで目標を交差するとpickup成立とする。
- 成立sampleは保持目標を返し、次sampleから通常mappingへ移る。
- 保持目標0では中立sampleでpickupも成立する。
- 許容幅、offset、追加rate limitは設けない。
- 操作上の妥当性は実機で個別に検証する。

- キーボードの舵キーは舵チャネルを優先し、押下時・押下中はゲームパッド舵を中立待ちへ戻す。J/Lは重心チャネルだけを取得し、ゲームパッド舵を解除しない。解放後は身体軸のpickup再取得を要する。
- blur、suspend、resume、resetも再armするが、同じ接続がある間は選択indexを維持する。
- resetだけは新Flightのsnapshotから身体目標を初期化する。
- 停止中も接続世代を記録し、古い中立確認を流用しない。
- disposeはkeyboard・blur・接続イベントの全listenerと世代情報を解放する。
- Menu入力の機器選択・button履歴は別adapterの責務である。

### Phone VR Menuのゲームパッド

- Menu portは必須の`connection: { index, generation }`を返し、有効な選択接続を維持する。
- 同indexの再接続は新しい接続とし、ID・timestamp・poll objectを識別に使わない。
- 接続イベントを受信できるactiveな文書を前提とする。
- 非active時に通知されなかった再接続の識別は保証しない。

- portの`start`/`stop`はPhone VR tracking attemptが所有する。
- factory生成時はlistenerを登録せず、開始時に登録し、停止・取消・開始失敗・追跡失敗時に解除する。
- 部分開始失敗や解除例外でも全解除を試行し、旧callbackが新attemptを変更しないようにする。
- backendの終端と外部資源の解除成功を区別する。

- selectorは接続ごとにbuttonとframe時刻の履歴を持つ。
- 接続交代・全切断・resetでcursorを中央へ戻し、focusと旧履歴を破棄する。
- 新接続の初回sampleは経過時間0とし、保持中のprimary/backを履歴へ取り込む。
- 保持継続では操作せず、解放後の再押下から1回だけ操作する。
- 内部状態を外部UiAction dispatch前に確定し、dispatch例外で旧履歴を再使用しない。
- 操縦用の中立確認・身体pickupとは別の入力契約として扱う。

## 検証範囲

- 非有限command、範囲外authority、不正actuator limit・timestep、travel外stateを型付きエラーとし、途中のactuator状態を公開しない。
- Manual/Automaticの端点、Assistの減衰加算とclamp、Sharedの各軸混合、飽和、slew、境界値、拒否後の入力状態不変、決定性を検査する。
- J/L押下中のゲームパッド操舵継続と解放後の身体軸pickup、タッチスティック・スライダーの独立所有を検査する。
- feedbackの軸符号、極端な有限rate、合成roll momentを含む閉ループ減衰も確認する。

- 移動質量は無外力時の運動量・角運動量、非対称姿勢の慣性連成、移動限界、急変、数値収束、100 Hzの誤差を検査する。
- 初期身体位置・速度、目標列、実位置・速度・加速度、合成重心offsetと質量特性を記録する。
- 同じ初期状態・機体・環境・舵入力列・身体目標列・刻みの決定性と、身体指令だけを変更した場合の軌道差を確認する。

- 数値積分と離散制御の刻み依存は[量別step-halving](verification.md)でphysics-onlyと連成の100/200/400 Hzへ分ける。
- 局所増大・減衰は離散線型化のJacobian/固有値と小摂動時系列を照合する。
- 明示したPlayable入力列、局所線型化、任意入力の安定性、実機fidelityを区別する。
- 機器切断・切替・再割当・tick割当・UI競合、身体状態と終端時刻の一致はadapterと保存queryを通して検査する。
