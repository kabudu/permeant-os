# Migration benchmarks from June 2026

These historical timings cover migration, not Agent Seeds recovery. See the [evidence index](evidence-index.md) for the underlying tests.

| Run | Target | Source mode | Transport | Seq len | Total time (ms) | Effective bandwidth (Gbps) | Manifest |
| --- | --- | --- | --- | ---: | ---: | ---: | --- |
| AWS long-horizon WSS QATQ round trip | `g4dn.xlarge` | live MLX | production `wss://`/mTLS + QATQ complex graph-bound vLLM prefix-cache attachment + 128-token fidelity + target graph resume + vLLM reverse export API + MLX reverse import + origin return-home proof | 1920 | 431701.159583 | 0.0004952710276217939 | `migration-20260621-053602-9938-manifest.json` |
| AWS production WSS QATQ round trip | `g4dn.xlarge` | live MLX | production `wss://`/mTLS + QATQ complex graph-bound vLLM prefix-cache attachment + target graph resume + vLLM reverse export API + MLX reverse import + origin return-home proof | 2016 | 414148.584541 | 0.00048287964700385205 | `migration-20260620-225636-64284-manifest.json` |
| AWS QATQ reverse runtime round trip | `g4dn.xlarge` | live MLX | SSH tunnel + QATQ complex graph-bound vLLM prefix-cache attachment + target graph resume + vLLM reverse export API + MLX reverse import + origin return-home proof | 2016 | 389327.437458 | 0.0007638025225847906 | `migration-20260620-211207-46427-manifest.json` |
| AWS QATQ agent-activity continuation | `g4dn.xlarge` | live MLX | SSH tunnel + QATQ complex graph-bound vLLM prefix-cache attachment + target-side graph resume | 2016 | 389836.2535 | 0.0008036472740685385 | `migration-20260620-184608-67621-manifest.json` |
| AWS QATQ complex graph-attached fidelity | `g4dn.xlarge` | live MLX | SSH tunnel + QATQ complex graph-bound vLLM prefix-cache attachment | 2016 | 386467.57175 | 0.0008050778400958065 | `migration-20260620-173846-50882-manifest.json` |
| AWS complex graph-attached real-runtime fidelity | `g4dn.xlarge` | live MLX | SSH tunnel + complex graph-bound vLLM prefix-cache attachment | 2016 | 426187.141167 | 0.005626112414656161 | `migration-20260620-170130-37116-manifest.json` |
| AWS graph-attached FP8 fidelity | `g4dn.xlarge` | live MLX | SSH tunnel + FP8 graph-bound vLLM prefix-cache attachment | 2016 | 389689.972334 | 0.0015973124508454 | `migration-20260620-162809-25370-manifest.json` |
| AWS graph-attached real-runtime fidelity | `g4dn.xlarge` | live MLX | SSH tunnel + graph-bound vLLM prefix-cache attachment | 2016 | 396126.852875 | 0.005531747332504151 | `migration-20260620-153940-11152-manifest.json` |
| AWS real-runtime fidelity | `g4dn.xlarge` | live MLX | SSH tunnel + vLLM prefix-cache attachment | 2016 | see run doc | see run doc | `migration-20260616-231535-66524-manifest.json` |
| AWS GPU | `g4dn.xlarge` | live MLX | SSH tunnel to daemon | 2048 | 25245.342833 | 0.001438227963385703 | `migration-20260615-215310-60139-manifest.json` |
| AWS real runtime | `g4dn.xlarge` | live MLX | SSH tunnel + in-process vLLM hook | 2048 | 49105.921208 | 0.0016397366763484056 | `migration-20260615-232818-54818-manifest.json` |
| AWS CPU fallback | `t3.medium` | live MLX | SSH tunnel to daemon | 2048 | 23106.294833 | 0.0017053993142176205 | `migration-20260615-195032-6976-manifest.json` |
| Runpod live-source proof | RTX 3090 | live MLX | SSH tunnel to daemon | 2048 | 156377.4295 | 0.00011692589682723728 | `migration-20260614-154223-70658-manifest.json` |
| Runpod HTTP-bridge proof | RTX 3090 | live MLX | HTTP bridge | 2048 | 54649.212125 | 0.0016446839797195588 | `migration-20260614-195346-87816-manifest.json` |
